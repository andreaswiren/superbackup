//! The slice of SVG that Lucide is drawn in, flattened to polylines.
//!
//! # Why this exists rather than `resvg`
//!
//! `resvg` is already in the tree: the tray uses it to turn a handful of SVGs
//! into bitmaps at the sizes a notification area asks for. The window is a
//! different problem. An icon there is drawn at whatever size the layout
//! wants, in whatever colour the theme says, on every frame, and one of them
//! turns. A bitmap atlas answers that with a re-rasterisation on every DPI
//! change and a texture per size; a list of points answers it with nothing at
//! all, because `epaint` already strokes polylines.
//!
//! Lucide makes this cheap. Every icon is a 24 x 24 drawing made of strokes,
//! in seven element types, with no transforms, no groups, no styles and no
//! references. That is a few hundred lines to parse, and they are here.
//!
//! # Strict on purpose
//!
//! Anything this module does not understand is an error: an element outside
//! the seven, a `transform`, a `viewBox` that is not the 24-unit grid, a path
//! command it has not heard of. The files are vendored and every one of them
//! is parsed by a test, so the strictness costs nothing at runtime and buys
//! the property that matters: an icon added next year either draws correctly
//! or fails the build. Skipping what is not understood would draw most of an
//! icon, which is worse than drawing none of it, because it passes review.
//!
//! # What comes out
//!
//! [`Subpath`]s: runs of points on the 24-unit grid, already flattened, each
//! either open, closed, or a single point (Lucide draws a dot as a line one
//! hundredth of a unit long and lets the round cap do the work). Stroke width,
//! colour and caps are not read from the file. Lucide ships at a 2-unit
//! stroke; this interface draws at 1.5 (`DESIGN_SYSTEM.md` section 5.1), and
//! that decision belongs to the painter, not to the asset.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]
use std::f64::consts::{PI, TAU};
use std::fmt;

use egui::Pos2;

/// The side of the square every icon is drawn on.
pub const GRID: f32 = 24.0;

/// How far a flattened curve may stray from the true one, in grid units.
///
/// The largest an icon is drawn is 48 points, which on a 2x display is four
/// physical pixels to the unit. Two hundredths of a unit is then under a tenth
/// of a pixel: below what anti-aliasing can show, and it costs about fifty
/// segments for the largest circle in the set.
const TOLERANCE: f64 = 0.02;

/// The widest angle one segment of an arc may span.
///
/// The tolerance alone would let a corner of radius one half be three
/// segments, which is accurate to the pixel and visibly a polygon in the
/// direction the stroke travels. It also keeps the samples of a quarter turn
/// on the quarter points, so the top of a circle is a vertex rather than the
/// middle of a chord, which is what the pixel fitting in `hint` looks for.
const MAX_ARC_STEP: f64 = PI / 8.0;

/// A subpath smaller than this in both directions is a dot.
const DOT_EXTENT: f64 = 0.05;

/// One run of the pen, flattened.
#[derive(Debug, Clone, PartialEq)]
pub struct Subpath {
    /// On the 24-unit grid. Never empty; one point means a dot. A closed
    /// subpath does not repeat its first point at the end.
    pub points: Vec<Pos2>,
    pub closed: bool,
    /// The element carried `fill="currentColor"`. A handful of Lucide icons
    /// use it for a solid pip: the hole in a key, the paint on a palette.
    pub filled: bool,
}

impl Subpath {
    /// A stroke with no length, which round caps turn into a disc.
    pub fn is_dot(&self) -> bool {
        self.points.len() == 1
    }
}

/// Why a file could not be drawn. The text is for a test failure, and names
/// the thing that was not understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

fn fail<T>(message: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError(message.into()))
}

/// Parse one Lucide SVG file into its strokes.
pub fn parse(svg: &str) -> Result<Vec<Subpath>, ParseError> {
    let mut root_seen = false;
    // `fill` is inherited. Lucide sets `fill="none"` on the root and overrides
    // it on the few elements that are solid.
    let mut inherited_fill = false;
    let mut out = Vec::new();

    for element in elements(svg)? {
        if element.name == "svg" {
            if root_seen {
                return fail("a nested <svg> is not part of the subset this parser draws");
            }
            root_seen = true;
            let view_box = element.required("viewBox")?;
            let numbers: Vec<f64> = view_box
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|part| !part.is_empty())
                .map(|part| part.parse::<f64>())
                .collect::<Result<_, _>>()
                .map_err(|_| ParseError(format!("viewBox \"{view_box}\" is not four numbers")))?;
            if numbers != [0.0, 0.0, f64::from(GRID), f64::from(GRID)] {
                // Everything downstream assumes the 24-unit grid: the stroke
                // width, the centre of rotation, the pixel fitting. A file on
                // another grid would draw at the wrong size without complaint.
                return fail(format!("viewBox \"{view_box}\" is not the 24-unit Lucide grid"));
            }
            inherited_fill = element.get("fill").is_some_and(|fill| fill != "none");
            continue;
        }
        if !root_seen {
            return fail(format!("<{}> appears before the <svg> root", element.name));
        }
        if element.get("transform").is_some() {
            return fail(format!(
                "<{}> carries a transform, which this parser does not apply",
                element.name
            ));
        }
        let filled = match element.get("fill") {
            None => inherited_fill,
            Some("none") => false,
            Some(_) => true,
        };

        let mut pen = Pen::default();
        match element.name {
            "path" => trace_path(element.required("d")?, &mut pen)?,
            "circle" => {
                let radius = element.length("r")?;
                pen.ellipse(element.number("cx")?, element.number("cy")?, radius, radius);
            }
            "ellipse" => {
                let (rx, ry) = (element.length("rx")?, element.length("ry")?);
                pen.ellipse(element.number("cx")?, element.number("cy")?, rx, ry);
            }
            "rect" => {
                let (width, height) = (element.length("width")?, element.length("height")?);
                // One radius given means both; neither may exceed half a side.
                let (rx, ry) = match (element.optional("rx")?, element.optional("ry")?) {
                    (None, None) => (0.0, 0.0),
                    (Some(r), None) | (None, Some(r)) => (r, r),
                    (Some(rx), Some(ry)) => (rx, ry),
                };
                if rx < 0.0 || ry < 0.0 {
                    return fail("<rect> has a negative corner radius");
                }
                pen.rect(
                    element.number("x")?,
                    element.number("y")?,
                    width,
                    height,
                    rx.min(width / 2.0),
                    ry.min(height / 2.0),
                );
            }
            "line" => {
                pen.move_to([element.number("x1")?, element.number("y1")?]);
                pen.line_to([element.number("x2")?, element.number("y2")?]);
            }
            "polyline" | "polygon" => {
                let points = element.required("points")?;
                let mut lexer = Lexer::new(points);
                let mut first = true;
                while lexer.at_number() {
                    let point = lexer.point([0.0, 0.0])?;
                    if first {
                        pen.move_to(point);
                    } else {
                        pen.line_to(point);
                    }
                    first = false;
                }
                if !lexer.at_end() {
                    return fail(format!("points \"{points}\" is not a list of numbers"));
                }
                if element.name == "polygon" {
                    pen.close();
                }
            }
            other => {
                return fail(format!("<{other}> is not part of the subset this parser draws"));
            }
        }
        out.extend(pen.finish(filled));
    }

    if !root_seen {
        return fail("there is no <svg> root");
    }
    if out.is_empty() {
        return fail("the file draws nothing");
    }
    Ok(out)
}

/// Parse and flatten one path's `d` attribute.
pub fn parse_path(d: &str) -> Result<Vec<Subpath>, ParseError> {
    let mut pen = Pen::default();
    trace_path(d, &mut pen)?;
    Ok(pen.finish(false))
}

// ---------------------------------------------------------------------------
// Elements
// ---------------------------------------------------------------------------

struct Element<'a> {
    name: &'a str,
    attributes: Vec<(&'a str, &'a str)>,
}

impl<'a> Element<'a> {
    fn get(&self, name: &str) -> Option<&'a str> {
        self.attributes.iter().find(|(key, _)| *key == name).map(|(_, value)| *value)
    }

    fn required(&self, name: &str) -> Result<&'a str, ParseError> {
        match self.get(name) {
            Some(value) => Ok(value),
            None => fail(format!("<{}> has no {name}", self.name)),
        }
    }

    /// A plain number. Units and percentages are refused, not guessed at.
    fn optional(&self, name: &str) -> Result<Option<f64>, ParseError> {
        let Some(text) = self.get(name) else {
            return Ok(None);
        };
        match text.trim().parse::<f64>() {
            Ok(value) if value.is_finite() => Ok(Some(value)),
            _ => fail(format!("<{}> {name}=\"{text}\" is not a number", self.name)),
        }
    }

    /// A coordinate, which SVG defaults to zero when it is left out.
    fn number(&self, name: &str) -> Result<f64, ParseError> {
        Ok(self.optional(name)?.unwrap_or(0.0))
    }

    /// A radius or a side: required, and not negative.
    fn length(&self, name: &str) -> Result<f64, ParseError> {
        match self.optional(name)? {
            Some(value) if value >= 0.0 => Ok(value),
            Some(_) => fail(format!("<{}> has a negative {name}", self.name)),
            None => fail(format!("<{}> has no {name}", self.name)),
        }
    }
}

/// Every start tag in the document, in order, with its attributes.
///
/// This is not an XML parser and does not try to be one: no entities, no
/// namespaces, no text nodes, no check that tags balance. Lucide files have
/// none of the first three, and the last cannot change what is drawn.
fn elements(svg: &str) -> Result<Vec<Element<'_>>, ParseError> {
    let mut out = Vec::new();
    let mut rest = svg;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            let Some(end) = comment.find("-->") else {
                return fail("a comment is never closed");
            };
            rest = &comment[end + 3..];
            continue;
        }
        if rest.starts_with(['?', '!', '/']) {
            // A declaration, a doctype or an end tag: nothing to draw.
            let Some(end) = rest.find('>') else {
                return fail("a tag is never closed");
            };
            rest = &rest[end + 1..];
            continue;
        }

        let name_end =
            rest.find(|c: char| c.is_whitespace() || c == '>' || c == '/').unwrap_or(rest.len());
        let name = &rest[..name_end];
        if name.is_empty() {
            return fail("a tag has no name");
        }
        rest = &rest[name_end..];

        let mut attributes = Vec::new();
        loop {
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix("/>").or_else(|| rest.strip_prefix('>')) {
                rest = after;
                break;
            }
            let Some(equals) = rest.find('=') else {
                return fail(format!("<{name}> is never closed"));
            };
            let key = rest[..equals].trim_end();
            if key.is_empty() || key.contains(|c: char| c.is_whitespace() || c == '>' || c == '<') {
                return fail(format!("<{name}> has a malformed attribute"));
            }
            let value = rest[equals + 1..].trim_start();
            let Some(quote) = value.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                return fail(format!("<{name}> {key} is not quoted"));
            };
            let value = &value[1..];
            let Some(end) = value.find(quote) else {
                return fail(format!("<{name}> {key} is never closed"));
            };
            attributes.push((key, &value[..end]));
            rest = &value[end + 1..];
        }
        out.push(Element { name, attributes });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Path data
// ---------------------------------------------------------------------------

/// Reads numbers out of path data, which is written to be short rather than
/// to be read.
///
/// The grammar lets a number end wherever the next character could not be
/// part of it, with no separator: `1.5.5` is 1.5 then .5, `-2-3` is -2 then
/// -3, and the two flags of an arc are single digits that may be run together
/// with each other and with the number that follows them, so `012` after an
/// arc's rotation is flag 0, flag 1, then 2. A lexer that splits on spaces and
/// commas reads all three of those wrongly, and draws something.
struct Lexer<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Lexer<'a> {
    fn new(text: &'a str) -> Lexer<'a> {
        Lexer { text, at: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn skip_separators(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_whitespace() || b == b',') {
            self.at += 1;
        }
    }

    fn at_end(&mut self) -> bool {
        self.skip_separators();
        self.peek().is_none()
    }

    fn at_number(&mut self) -> bool {
        self.skip_separators();
        matches!(self.peek(), Some(b'0'..=b'9' | b'-' | b'+' | b'.'))
    }

    fn digits(&self, from: usize) -> usize {
        self.text.as_bytes()[from..].iter().take_while(|b| b.is_ascii_digit()).count()
    }

    fn number(&mut self) -> Result<f64, ParseError> {
        self.skip_separators();
        let bytes = self.text.as_bytes();
        let begin = self.at;
        let mut end = begin;
        if matches!(bytes.get(end), Some(b'+' | b'-')) {
            end += 1;
        }
        let whole = self.digits(end);
        end += whole;
        let mut fraction = 0;
        if bytes.get(end) == Some(&b'.') {
            fraction = self.digits(end + 1);
            // A point with digits on neither side is not a number, and a
            // point after a finished fraction starts the next one.
            if whole + fraction > 0 {
                end += 1 + fraction;
            }
        }
        if whole + fraction == 0 {
            return fail(format!("expected a number at offset {begin} of \"{}\"", self.text));
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let mut exponent = end + 1;
            if matches!(bytes.get(exponent), Some(b'+' | b'-')) {
                exponent += 1;
            }
            let digits = self.digits(exponent);
            if digits > 0 {
                end = exponent + digits;
            }
        }
        let text = &self.text[begin..end];
        self.at = end;
        match text.parse::<f64>() {
            Ok(value) if value.is_finite() => Ok(value),
            _ => fail(format!("\"{text}\" is not a number")),
        }
    }

    /// One of an arc's two flags: exactly one character, `0` or `1`.
    fn flag(&mut self) -> Result<bool, ParseError> {
        self.skip_separators();
        let flag = match self.peek() {
            Some(b'0') => false,
            Some(b'1') => true,
            _ => {
                return fail(format!(
                    "expected an arc flag at offset {} of \"{}\"",
                    self.at, self.text
                ))
            }
        };
        self.at += 1;
        Ok(flag)
    }

    fn point(&mut self, base: [f64; 2]) -> Result<[f64; 2], ParseError> {
        let x = self.number()?;
        let y = self.number()?;
        Ok([base[0] + x, base[1] + y])
    }

    fn command(&mut self) -> Result<Option<char>, ParseError> {
        self.skip_separators();
        match self.peek() {
            None => Ok(None),
            Some(letter) if letter.is_ascii_alphabetic() => {
                self.at += 1;
                Ok(Some(letter as char))
            }
            Some(_) => {
                fail(format!("expected a command at offset {} of \"{}\"", self.at, self.text))
            }
        }
    }
}

/// Which family of curve the last segment was, and its final control point.
/// The smooth commands reflect it, but only across their own family: an `S`
/// after a `Q` starts from the current point, as if there were no curve.
#[derive(Clone, Copy)]
enum Control {
    Cubic([f64; 2]),
    Quadratic([f64; 2]),
}

fn reflected(control: [f64; 2], about: [f64; 2]) -> [f64; 2] {
    [2.0 * about[0] - control[0], 2.0 * about[1] - control[1]]
}

fn trace_path(d: &str, pen: &mut Pen) -> Result<(), ParseError> {
    let mut lexer = Lexer::new(d);
    let mut current = [0.0, 0.0];
    let mut start = [0.0, 0.0];
    let mut control: Option<Control> = None;
    let mut started = false;

    while let Some(letter) = lexer.command()? {
        let relative = letter.is_ascii_lowercase();
        let command = letter.to_ascii_uppercase();
        if !started && command != 'M' {
            return fail(format!("path \"{d}\" does not begin with a moveto"));
        }
        started = true;

        if command == 'Z' {
            pen.close();
            // The pen is back where the subpath began, and a command that
            // follows without a moveto draws from there.
            current = start;
            control = None;
            continue;
        }

        // A command letter is followed by one set of arguments or by several:
        // repeating the letter is optional. After a moveto the repeats are
        // linetos, which is how `M20 6 9 17l-5-5` draws a tick.
        let mut first = true;
        loop {
            let base = if relative { current } else { [0.0, 0.0] };
            let mut next_control = None;
            match command {
                'M' => {
                    let to = lexer.point(base)?;
                    if first {
                        pen.move_to(to);
                        start = to;
                    } else {
                        pen.line_to(to);
                    }
                    current = to;
                }
                'L' => {
                    let to = lexer.point(base)?;
                    pen.resume(current);
                    pen.line_to(to);
                    current = to;
                }
                'H' => {
                    let to = [base[0] + lexer.number()?, current[1]];
                    pen.resume(current);
                    pen.line_to(to);
                    current = to;
                }
                'V' => {
                    let to = [current[0], base[1] + lexer.number()?];
                    pen.resume(current);
                    pen.line_to(to);
                    current = to;
                }
                'C' | 'S' => {
                    let c1 = if command == 'C' {
                        lexer.point(base)?
                    } else {
                        match control {
                            Some(Control::Cubic(previous)) => reflected(previous, current),
                            _ => current,
                        }
                    };
                    let c2 = lexer.point(base)?;
                    let to = lexer.point(base)?;
                    pen.resume(current);
                    pen.cubic(current, c1, c2, to);
                    next_control = Some(Control::Cubic(c2));
                    current = to;
                }
                'Q' | 'T' => {
                    let c = if command == 'Q' {
                        lexer.point(base)?
                    } else {
                        match control {
                            Some(Control::Quadratic(previous)) => reflected(previous, current),
                            _ => current,
                        }
                    };
                    let to = lexer.point(base)?;
                    pen.resume(current);
                    pen.quadratic(current, c, to);
                    next_control = Some(Control::Quadratic(c));
                    current = to;
                }
                'A' => {
                    let rx = lexer.number()?;
                    let ry = lexer.number()?;
                    let rotation = lexer.number()?;
                    let large = lexer.flag()?;
                    let sweep = lexer.flag()?;
                    let to = lexer.point(base)?;
                    pen.resume(current);
                    pen.arc(current, rx, ry, rotation, large, sweep, to);
                    current = to;
                }
                other => {
                    return fail(format!("'{other}' in \"{d}\" is not a path command"));
                }
            }
            control = next_control;
            first = false;
            if !lexer.at_number() {
                break;
            }
        }
    }

    if !started {
        return fail("the path is empty");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Flattening
// ---------------------------------------------------------------------------

/// Collects points in double precision and hands back `f32` polylines.
///
/// The arc conversion subtracts nearly equal squares; for a half circle, which
/// Lucide draws constantly, the quantity under the root is zero in exact
/// arithmetic and noise in `f32`.
#[derive(Default)]
struct Pen {
    done: Vec<(Vec<[f64; 2]>, bool)>,
    points: Vec<[f64; 2]>,
    /// Whether anything has been drawn since the last moveto. A moveto on its
    /// own draws nothing; a moveto and a zero-length line draw a dot.
    drawn: bool,
}

impl Pen {
    fn move_to(&mut self, to: [f64; 2]) {
        self.end(false);
        self.points.push(to);
    }

    /// Begin a subpath at `from` if none is open, which is the case straight
    /// after a closepath.
    fn resume(&mut self, from: [f64; 2]) {
        if self.points.is_empty() {
            self.points.push(from);
        }
    }

    fn line_to(&mut self, to: [f64; 2]) {
        self.drawn = true;
        self.points.push(to);
    }

    fn close(&mut self) {
        self.end(true);
    }

    fn end(&mut self, closed: bool) {
        let points = std::mem::take(&mut self.points);
        if self.drawn {
            self.done.push((points, closed));
        }
        self.drawn = false;
    }

    fn cubic(&mut self, p0: [f64; 2], p1: [f64; 2], p2: [f64; 2], p3: [f64; 2]) {
        // The chord error of a uniformly subdivided curve is bounded by its
        // second derivative, which for a cubic is at most six times the larger
        // second difference of its control points.
        let bend = second_difference(p0, p1, p2).max(second_difference(p1, p2, p3));
        let steps = steps_for(6.0 * bend);
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.line_to([
                a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0],
                a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1],
            ]);
        }
    }

    fn quadratic(&mut self, p0: [f64; 2], p1: [f64; 2], p2: [f64; 2]) {
        let steps = steps_for(2.0 * second_difference(p0, p1, p2));
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let u = 1.0 - t;
            let (a, b, c) = (u * u, 2.0 * u * t, t * t);
            self.line_to([a * p0[0] + b * p1[0] + c * p2[0], a * p0[1] + b * p1[1] + c * p2[1]]);
        }
    }

    /// An elliptical arc given the way path data gives it: two end points, two
    /// radii, and two flags choosing one of the four arcs that fit.
    ///
    /// This is the conversion in the SVG implementation notes (F.6.5 and
    /// F.6.6), including the two rules that are easy to leave out: a zero
    /// radius means a straight line, and radii too small to span the end
    /// points are scaled up until they just do.
    #[allow(clippy::too_many_arguments)]
    fn arc(
        &mut self,
        from: [f64; 2],
        rx: f64,
        ry: f64,
        rotation_degrees: f64,
        large: bool,
        sweep: bool,
        to: [f64; 2],
    ) {
        if from == to {
            return;
        }
        let (mut rx, mut ry) = (rx.abs(), ry.abs());
        if rx == 0.0 || ry == 0.0 {
            self.line_to(to);
            return;
        }
        let (sin, cos) = rotation_degrees.to_radians().sin_cos();

        // The end points in a frame centred between them and turned to the
        // ellipse's axes.
        let half = [(from[0] - to[0]) / 2.0, (from[1] - to[1]) / 2.0];
        let x = cos * half[0] + sin * half[1];
        let y = -sin * half[0] + cos * half[1];

        let reach = (x * x) / (rx * rx) + (y * y) / (ry * ry);
        if reach > 1.0 {
            rx *= reach.sqrt();
            ry *= reach.sqrt();
        }

        let numerator = rx * rx * ry * ry - rx * rx * y * y - ry * ry * x * x;
        let denominator = rx * rx * y * y + ry * ry * x * x;
        let mut factor = (numerator / denominator).max(0.0).sqrt();
        if large == sweep {
            factor = -factor;
        }
        let centre_x = factor * rx * y / ry;
        let centre_y = -factor * ry * x / rx;
        let centre = [
            cos * centre_x - sin * centre_y + (from[0] + to[0]) / 2.0,
            sin * centre_x + cos * centre_y + (from[1] + to[1]) / 2.0,
        ];

        let begin = ((y - centre_y) / ry).atan2((x - centre_x) / rx);
        let finish = ((-y - centre_y) / ry).atan2((-x - centre_x) / rx);
        // With y pointing down, a positive sweep is clockwise on screen, and
        // the flag asks for exactly that.
        let mut delta = finish - begin;
        if sweep && delta < 0.0 {
            delta += TAU;
        } else if !sweep && delta > 0.0 {
            delta -= TAU;
        }

        self.sweep(centre, rx, ry, (sin, cos), begin, delta);
        // Land on the end point the file gave, not on where the trigonometry
        // put it: the next segment starts there, and a join that misses by a
        // rounding error is a visible notch in a thick stroke.
        if let Some(last) = self.points.last_mut() {
            *last = to;
        }
    }

    /// Points along an ellipse from angle `begin` through `delta`, not
    /// including the first.
    ///
    /// The sweep is cut at every quarter point it crosses, so that the
    /// leftmost, rightmost, highest and lowest points of an upright ellipse
    /// are vertices and not the middles of chords. That costs nothing in
    /// accuracy and it is what lets `hint` find the edge of a round shape:
    /// a circle sampled from an arbitrary angle has no point on its own
    /// bounding box.
    fn sweep(
        &mut self,
        centre: [f64; 2],
        rx: f64,
        ry: f64,
        turn: (f64, f64),
        begin: f64,
        delta: f64,
    ) {
        if delta == 0.0 {
            return;
        }
        let quarter = PI / 2.0;
        let end = begin + delta;
        let forward = delta > 0.0;
        let mut from = begin;
        loop {
            // The next quarter point strictly ahead. The allowance stops a
            // start that is a rounding error short of one from producing a
            // segment a millionth of a unit long.
            let index = from / quarter;
            let boundary = if forward {
                ((index + 1e-6).floor() + 1.0) * quarter
            } else {
                ((index - 1e-6).ceil() - 1.0) * quarter
            };
            let last = if forward { boundary >= end - 1e-6 } else { boundary <= end + 1e-6 };
            let to = if last { end } else { boundary };
            self.sweep_between(centre, rx, ry, turn, from, to);
            if last {
                break;
            }
            from = to;
        }
    }

    fn sweep_between(
        &mut self,
        centre: [f64; 2],
        rx: f64,
        ry: f64,
        (sin, cos): (f64, f64),
        from: f64,
        to: f64,
    ) {
        let radius = rx.max(ry);
        // The sagitta of a chord spanning angle `a` on a circle of radius `r`
        // is r(1 - cos(a/2)); solve for the angle that keeps it in tolerance.
        let by_tolerance =
            if radius > TOLERANCE { 2.0 * (1.0 - TOLERANCE / radius).acos() } else { MAX_ARC_STEP };
        let step = by_tolerance.min(MAX_ARC_STEP);
        // The allowance keeps a quarter turn at exactly four steps when its
        // angle comes out a rounding error over a right angle.
        let steps = (((to - from).abs() / step) - 1e-9).ceil().max(1.0) as usize;
        for i in 1..=steps {
            let angle = from + (to - from) * i as f64 / steps as f64;
            let (s, c) = angle.sin_cos();
            self.line_to([
                centre[0] + rx * c * cos - ry * s * sin,
                centre[1] + rx * c * sin + ry * s * cos,
            ]);
        }
    }

    /// A whole ellipse, starting at three o'clock as the SVG shapes do.
    fn ellipse(&mut self, cx: f64, cy: f64, rx: f64, ry: f64) {
        if rx == 0.0 || ry == 0.0 {
            // SVG's rule: a zero radius disables the element.
            return;
        }
        self.move_to([cx + rx, cy]);
        self.sweep([cx, cy], rx, ry, (0.0, 1.0), 0.0, TAU);
        self.close();
    }

    fn rect(&mut self, x: f64, y: f64, width: f64, height: f64, rx: f64, ry: f64) {
        if width == 0.0 || height == 0.0 {
            return;
        }
        let (right, bottom) = (x + width, y + height);
        if rx == 0.0 || ry == 0.0 {
            self.move_to([x, y]);
            self.line_to([right, y]);
            self.line_to([right, bottom]);
            self.line_to([x, bottom]);
            self.close();
            return;
        }
        let upright = (0.0, 1.0);
        self.move_to([x + rx, y]);
        self.line_to([right - rx, y]);
        self.sweep([right - rx, y + ry], rx, ry, upright, -PI / 2.0, PI / 2.0);
        self.line_to([right, bottom - ry]);
        self.sweep([right - rx, bottom - ry], rx, ry, upright, 0.0, PI / 2.0);
        self.line_to([x + rx, bottom]);
        self.sweep([x + rx, bottom - ry], rx, ry, upright, PI / 2.0, PI / 2.0);
        self.line_to([x, y + ry]);
        self.sweep([x + rx, y + ry], rx, ry, upright, PI, PI / 2.0);
        self.close();
    }

    fn finish(mut self, filled: bool) -> Vec<Subpath> {
        self.end(false);
        self.done
            .into_iter()
            .map(|(raw, closed)| {
                // Drop repeats, so no segment has zero length: the stroker
                // takes a direction from every one of them.
                let mut points: Vec<[f64; 2]> = Vec::with_capacity(raw.len());
                for point in raw {
                    if points.last().is_none_or(|last| distance(*last, point) > 1e-9) {
                        points.push(point);
                    }
                }
                if closed
                    && points.len() > 1
                    && distance(points[0], points[points.len() - 1]) < 1e-9
                {
                    points.pop();
                }

                let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
                for point in &points {
                    for axis in 0..2 {
                        low[axis] = low[axis].min(point[axis]);
                        high[axis] = high[axis].max(point[axis]);
                    }
                }
                let dot = high[0] - low[0] < DOT_EXTENT && high[1] - low[1] < DOT_EXTENT;
                if dot {
                    points = vec![[(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0]];
                }

                Subpath {
                    // A "closed" pair of points is a line drawn there and
                    // back, which is the same ink as the line.
                    closed: closed && points.len() > 2,
                    points: points.iter().map(|p| Pos2::new(p[0] as f32, p[1] as f32)).collect(),
                    filled,
                }
            })
            .collect()
    }
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// |a - 2b + c|: how far `b` is from the midpoint of its neighbours, doubled.
fn second_difference(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (a[0] - 2.0 * b[0] + c[0]).hypot(a[1] - 2.0 * b[1] + c[1])
}

/// Segments needed to keep a curve whose second derivative is bounded by
/// `bound` within tolerance: the chord error over a step `h` is `bound * h^2 / 8`.
fn steps_for(bound: f64) -> usize {
    ((bound / (8.0 * TOLERANCE)).sqrt().ceil() as usize).clamp(1, 96)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(d: &str) -> Subpath {
        let mut subpaths = parse_path(d).unwrap_or_else(|e| panic!("{d}: {e}"));
        assert_eq!(subpaths.len(), 1, "{d} should be one subpath");
        subpaths.remove(0)
    }

    fn xy(subpath: &Subpath) -> Vec<(f32, f32)> {
        subpath.points.iter().map(|p| (p.x, p.y)).collect()
    }

    fn bounds(points: &[Pos2]) -> (f32, f32, f32, f32) {
        let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in points {
            b = (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y));
        }
        b
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.021
    }

    /// `check.svg`. The pairs after a moveto are linetos, and they inherit
    /// its case: the second pair here is absolute because the `M` was. Read as
    /// a second moveto it draws nothing; read as relative it draws a tick that
    /// leaves the icon.
    #[test]
    fn pairs_after_a_moveto_are_linetos() {
        let tick = only("M20 6 9 17l-5-5");
        assert_eq!(xy(&tick), [(20.0, 6.0), (9.0, 17.0), (4.0, 12.0)]);
        assert!(!tick.closed);

        // `chevron-down.svg`: the same rule under a relative moveto, where
        // the first pair is still absolute because nothing precedes it.
        let chevron = only("m6 9 6 6 6-6");
        assert_eq!(xy(&chevron), [(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]);
    }

    /// Path data is minified: a sign or a second decimal point ends a number
    /// with nothing in between. Splitting on whitespace reads `-5-5` as one
    /// token and `.5.5` as another, and both fail or, worse, parse.
    #[test]
    fn numbers_end_where_the_next_one_begins() {
        let mut lexer = Lexer::new("1.5.5-2-3,4e1 .01-.5e-1+7");
        let mut numbers = Vec::new();
        while lexer.at_number() {
            numbers.push(lexer.number().expect("a number"));
        }
        assert_eq!(numbers, [1.5, 0.5, -2.0, -3.0, 40.0, 0.01, -0.05, 7.0]);
        assert!(lexer.at_end());

        // From `folder.svg`, where it decides the shape of the tab.
        let folder = only("M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z");
        assert!(folder.closed);
        let (left, top, right, bottom) = bounds(&folder.points);
        assert!(near(left, 2.0) && near(top, 3.0) && near(right, 22.0) && near(bottom, 20.0));
    }

    /// The two flags of an arc are one character each and need no separator,
    /// from each other or from what follows. `a2 2 0 012 2` is a rotation of
    /// 0, flags 0 and 1, and an end point of (2, 2) - not a rotation of 0 and
    /// then the number 12. Lucide at the pinned tag happens to space its
    /// flags out; older releases and every optimiser do not.
    #[test]
    fn arc_flags_need_no_separators() {
        let spaced = only("M4 4a2 2 0 0 1 2 2");
        let packed = only("M4 4a2 2 0 012 2");
        assert_eq!(packed, spaced);
        assert_eq!(packed.points.last().map(|p| (p.x, p.y)), Some((6.0, 6.0)));

        // Both flags set and run into a negative coordinate.
        let both = only("M12 2a10 10 0 110 20");
        assert_eq!(both.points.last().map(|p| (p.x, p.y)), Some((12.0, 22.0)));
    }

    /// The sweep flag chooses the side the arc bulges to, and getting it
    /// backwards still joins the same two points - it just draws the other
    /// half of the circle. A bounding box tells the two apart; the end points
    /// cannot.
    #[test]
    fn an_arc_bulges_to_the_side_its_sweep_flag_says() {
        // From the top of a circle of radius 10 to the bottom, clockwise on
        // screen: through three o'clock.
        let right = only("M12 2a10 10 0 0 1 0 20");
        let (left, top, far, bottom) = bounds(&right.points);
        assert!(near(left, 12.0) && near(far, 22.0), "bulges right: {left}..{far}");
        assert!(near(top, 2.0) && near(bottom, 22.0));

        // The same end points, anticlockwise: through nine o'clock.
        let left_half = only("M12 2a10 10 0 0 0 0 20");
        let (left, _, far, _) = bounds(&left_half.points);
        assert!(near(left, 2.0) && near(far, 12.0), "bulges left: {left}..{far}");

        // Every point is on the circle, not merely inside its box.
        for p in right.points.iter().chain(&left_half.points) {
            let radius = ((p.x - 12.0).powi(2) + (p.y - 12.0).powi(2)).sqrt();
            assert!((radius - 10.0).abs() < 1e-3, "({}, {}) is {radius} from the centre", p.x, p.y);
        }
    }

    /// The large-arc flag chooses between the short way round and the long
    /// way. A quarter-circle corner and the three-quarter remainder share
    /// their end points and their sweep direction.
    #[test]
    fn the_large_arc_flag_takes_the_long_way_round() {
        let short = only("M12 2a10 10 0 0 1 10 10");
        let (left, top, right, bottom) = bounds(&short.points);
        assert!(near(left, 12.0) && near(top, 2.0) && near(right, 22.0) && near(bottom, 12.0));

        let long = only("M12 2a10 10 0 1 0 10 10");
        let (left, top, right, bottom) = bounds(&long.points);
        assert!(near(left, 2.0) && near(top, 2.0) && near(right, 22.0) && near(bottom, 22.0));
    }

    /// `eye.svg` asks for a radius-1 arc between points that a radius-1
    /// circle only just spans, and half the set has an arc whose radii are a
    /// rounding error too small for its end points. The specification says to
    /// grow the radii until they fit; taking the root of the negative number
    /// instead is a NaN in every point that follows.
    #[test]
    fn radii_too_small_for_their_end_points_are_scaled_up() {
        let stretched = only("M0 12a1 1 0 0 1 24 0");
        assert!(stretched.points.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
        let (left, top, right, _) = bounds(&stretched.points);
        // A half circle of radius 12, which is the smallest that reaches.
        assert!(near(left, 0.0) && near(right, 24.0) && near(top, 0.0), "top is {top}");
    }

    /// A circle element has no path data to get wrong, but it is where a
    /// y-down coordinate system or a missing closing segment would show: all
    /// four sides must be reached, the outline must be closed, and the first
    /// point must not be repeated at the end, or the join there is drawn
    /// twice.
    #[test]
    fn a_circle_reaches_all_four_sides_and_closes_once() {
        let svg = r#"<svg viewBox="0 0 24 24" fill="none"><circle cx="12" cy="12" r="10" /></svg>"#;
        let parsed = parse(svg).expect("a circle");
        assert_eq!(parsed.len(), 1);
        let circle = &parsed[0];
        assert!(circle.closed && !circle.filled);
        let (left, top, right, bottom) = bounds(&circle.points);
        assert!((left - 2.0).abs() < 1e-4 && (right - 22.0).abs() < 1e-4);
        assert!((top - 2.0).abs() < 1e-4 && (bottom - 22.0).abs() < 1e-4);
        let (first, last) = (circle.points[0], circle.points[circle.points.len() - 1]);
        assert!((first - last).length() > 0.5, "the start point is repeated");
        // Smooth at the largest size it is drawn: the chord error stays
        // inside the tolerance, measured rather than assumed.
        for pair in circle.points.windows(2) {
            let mid = pair[0] + (pair[1] - pair[0]) / 2.0;
            let radius = ((mid.x - 12.0).powi(2) + (mid.y - 12.0).powi(2)).sqrt();
            assert!(10.0 - radius < 0.021, "a chord sags {} units", 10.0 - radius);
        }
    }

    /// `rect` has two rules a hand-rolled version forgets: one radius given
    /// means both, and a radius cannot exceed half the side it rounds.
    #[test]
    fn a_rounded_rectangle_keeps_its_box_and_rounds_its_corners() {
        let svg = r#"<svg viewBox="0 0 24 24" fill="none"><rect width="18" height="18" x="3" y="3" rx="2" /></svg>"#;
        let parsed = parse(svg).expect("a rect");
        let rect = &parsed[0];
        assert!(rect.closed);
        let (left, top, right, bottom) = bounds(&rect.points);
        assert_eq!((left, top, right, bottom), (3.0, 3.0, 21.0, 21.0));
        // The corner itself is cut off: nothing is within a radius of it
        // except along the arc.
        assert!(rect.points.iter().all(|p| (*p - Pos2::new(3.0, 3.0)).length() > 0.5));

        // A radius larger than the rectangle makes a pill, not a bow tie.
        let pill = parse(
            r#"<svg viewBox="0 0 24 24" fill="none"><rect width="6" height="16" x="4" y="4" rx="9" /></svg>"#,
        )
        .expect("a pill");
        let (left, top, right, bottom) = bounds(&pill[0].points);
        assert_eq!((left, top, right, bottom), (4.0, 4.0, 10.0, 20.0));
    }

    /// Lucide's dot. `list.svg` draws its bullets as `M3 5h.01`, and
    /// `circle-exclamation-point.svg` as a `<line>` from 12 to 12.01: a stroke
    /// too short to see, turned into a disc by its round caps. Kept as a
    /// two-point line it would be stroked as a hairline sliver.
    #[test]
    fn a_stroke_with_no_length_is_a_dot() {
        let bullet = only("M3 5h.01");
        assert!(bullet.is_dot());
        assert!(!bullet.closed);
        assert!((bullet.points[0].x - 3.005).abs() < 1e-4 && bullet.points[0].y == 5.0);

        let svg = r#"<svg viewBox="0 0 24 24" fill="none"><line x1="12" x2="12.01" y1="16" y2="16" /></svg>"#;
        assert!(parse(svg).expect("a line")[0].is_dot());

        // A moveto with nothing after it is not a dot. It is nothing.
        assert_eq!(parse_path("M3 5M8 5h13").expect("two movetos").len(), 1);
    }

    /// After a closepath the pen is back at the start of the subpath, and a
    /// drawing command that follows without a moveto begins a new subpath
    /// there. `Z` followed by a relative command is rare and entirely legal.
    #[test]
    fn drawing_resumes_from_the_start_after_a_closepath() {
        let parts = parse_path("M2 2h4v4zl-1 5").expect("two subpaths");
        assert_eq!(parts.len(), 2);
        assert!(parts[0].closed);
        assert_eq!(xy(&parts[0]), [(2.0, 2.0), (6.0, 2.0), (6.0, 6.0)]);
        assert_eq!(xy(&parts[1]), [(2.0, 2.0), (1.0, 7.0)]);
    }

    /// The smooth commands take their first control point from the previous
    /// curve, mirrored. `S` after a `C` must leave the join without a corner;
    /// `S` after anything else starts with no handle at all.
    #[test]
    fn smooth_curves_reflect_the_previous_control_point() {
        // Two halves of an S-bend. Written out in full, the second is
        // `C 16 12, 20 12, 20 8`: the reflection of (8, 12) about (12, 12).
        let smooth = only("M4 16C4 12 8 12 12 12S20 12 20 8");
        let spelled = only("M4 16C4 12 8 12 12 12C16 12 20 12 20 8");
        assert_eq!(smooth, spelled);

        let quadratic = only("M2 12Q7 2 12 12T22 12");
        let spelled = only("M2 12Q7 2 12 12Q17 22 22 12");
        assert_eq!(quadratic, spelled);
        let (_, top, _, bottom) = bounds(&quadratic.points);
        assert!(near(top, 7.0) && near(bottom, 17.0), "{top}..{bottom}");
    }

    /// Relative curves measure every control point from where the pen was
    /// when the command began, not from the previous control point.
    #[test]
    fn relative_curves_are_relative_to_the_start_of_the_segment() {
        let relative = only("M10 10c0 5 5 5 5 0");
        let absolute = only("M10 10C10 15 15 15 15 10");
        assert_eq!(relative, absolute);
    }

    /// What is not understood is refused. Each of these would otherwise draw
    /// part of an icon, or the whole of it in the wrong place.
    #[test]
    fn what_is_not_understood_is_an_error() {
        let wrap = |body: &str| format!(r#"<svg viewBox="0 0 24 24" fill="none">{body}</svg>"#);
        for (body, why) in [
            (r#"<g><path d="M1 1h2"/></g>"#, "a group"),
            (r#"<path d="M1 1h2" transform="rotate(45)"/>"#, "a transform"),
            (r#"<path d="M1 1h2x3"/>"#, "an unknown command"),
            (r#"<path d="L1 1h2"/>"#, "a path that does not start with a moveto"),
            (r#"<path d="M1 1a2 2 0 2 1 3 3"/>"#, "an arc flag that is not 0 or 1"),
            (r#"<path d="M1 1h"/>"#, "a command with no argument"),
            (r#"<circle cx="12" cy="12"/>"#, "a circle with no radius"),
            (r#"<rect width="50%" height="4"/>"#, "a percentage"),
            (r#"<path/>"#, "a path with no data"),
            ("", "an icon that draws nothing"),
        ] {
            assert!(parse(&wrap(body)).is_err(), "{why} was accepted");
        }
        assert!(
            parse(r#"<svg viewBox="0 0 16 16"><path d="M1 1h2"/></svg>"#).is_err(),
            "a drawing on a different grid was accepted"
        );
        assert!(parse(r#"<path d="M1 1h2"/>"#).is_err(), "a file with no root was accepted");
    }

    /// The header Lucide puts on every file, exactly as it is vendored: the
    /// attributes one per line, the comment-free body, the self-closed
    /// elements. `fill` is inherited from the root and overridden per element.
    #[test]
    fn a_whole_file_parses_with_its_fills() {
        let key_round = "<svg\n  xmlns=\"http://www.w3.org/2000/svg\"\n  width=\"24\"\n  \
                         height=\"24\"\n  viewBox=\"0 0 24 24\"\n  fill=\"none\"\n  \
                         stroke=\"currentColor\"\n  stroke-width=\"2\"\n  \
                         stroke-linecap=\"round\"\n  stroke-linejoin=\"round\"\n>\n  \
                         <!-- a comment with a <tag> in it -->\n  \
                         <path d=\"M2.586 17.414A2 2 0 0 0 2 18.828V21a1 1 0 0 0 1 1h3\" />\n  \
                         <circle cx=\"16.5\" cy=\"7.5\" r=\".5\" fill=\"currentColor\" />\n</svg>\n";
        let parsed = parse(key_round).expect("a Lucide file");
        assert_eq!(parsed.len(), 2);
        assert!(!parsed[0].filled && !parsed[0].closed);
        assert!(parsed[1].filled && parsed[1].closed);
    }
}
