//! Pixel fitting: nudging an icon's edges onto the pixel grid.
//!
//! # The problem
//!
//! Lucide is drawn on a 24-unit grid and this interface shows it at 14, 16 and
//! 20 points far more often than at 24. At 16 a unit is two thirds of a pixel
//! and the stroke is exactly one pixel wide, so a line at `x = 12` lands on the
//! boundary between two pixel columns and is drawn as two columns of half
//! strength: twice as wide and half as dark as the line next to it that
//! happened to land well. Scaled icons are not blurry everywhere. They are
//! blurry in some strokes and not in others, which reads as a smudge.
//!
//! # What is done about it
//!
//! What a font rasteriser does, in miniature. An icon is searched once for its
//! *stems*: the coordinates where a stroke runs along an axis - a straight
//! horizontal or vertical segment, the flat of a rounded rectangle, the top of
//! a circle, a dot. Those are the places where a stroke edge is parallel to
//! the pixel rows or columns, and so the only places where being half a pixel
//! off is visible as a doubled line rather than as ordinary anti-aliasing.
//!
//! At paint time each stem is moved, by half a pixel or so, until the outer
//! edge of its stroke sits on a pixel boundary. Everything between two stems
//! is moved by an interpolated amount, so the drawing stretches very slightly
//! instead of tearing: a diagonal still meets the stem it met before.
//!
//! # Symmetry
//!
//! Stems are rounded by their distance from the middle of the icon, not by
//! their position on the screen. A stem two units left of centre and one two
//! units right of it therefore move by the same amount in opposite directions,
//! and a symmetric icon stays symmetric - rounding each to the nearest pixel
//! independently leaves a grid of two boxes with one box a pixel wider than
//! the other, which is a worse fault than the blur it replaced.
//!
//! An icon with a stem exactly on its centre line - a plus, an `i` in a
//! circle, the hands of a clock - cannot be both centred and sharp when the
//! stroke is an odd number of pixels wide and the box an even number. The
//! centre stem is made sharp, every other stem is put a whole number of
//! pixels from it, and the whole drawing sits half a pixel right of (or
//! below) where it would have been. Every hand-hinted 16-pixel icon set makes
//! the same choice. Whole pixels from the centre stem, rather than outer
//! edges on boundaries, because the stems of such an icon are usually
//! parallel rules - the three lines of a list - and three rules drawn three
//! slightly different ways look like a mistake.
//!
//! Both rules rely on the icon's box being a whole number of pixels across,
//! which the painter arranges: mirror images cannot both be on the grid
//! around a centre that is a quarter of a pixel off it.
//!
//! # What it is not
//!
//! It does not touch diagonals or sharp corners: there is no sharp position
//! for the tip of a chevron, and moving it would change the angle of two short
//! lines by an amount the eye does catch. It is not applied to a rotated icon,
//! where no edge is axis-aligned and the fitting would make the spinner
//! shiver as it turned.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]
use egui::Vec2;

use super::svg::{Subpath, GRID};

/// A segment whose coordinate changes by less than this is axis-aligned.
const FLAT: f32 = 1e-3;

/// The shortest straight run worth fitting, in grid units. Below this it is a
/// serif or the flat of a tight corner, shorter than a pixel at the sizes
/// where fitting matters.
const MIN_STEM: f32 = 1.5;

/// The sharpest turn, in radians, that still counts as a curve passing
/// through an extreme rather than as a corner. Flattened arcs turn by at most
/// 22.5 degrees a vertex (`svg::MAX_ARC_STEP`); the corners Lucide draws on
/// purpose are 45 degrees and up.
pub const SMOOTH_TURN: f32 = 0.5;

/// Stems closer together than this, in grid units, are one stem.
const MERGE: f32 = 0.05;

/// A closed outline no larger than this, in grid units, is fitted as one
/// thing rather than edge by edge. The pips of an ellipsis are two units
/// across, which at 16 pixels is a pixel and a third: fitting their two sides
/// separately would make each a different width from its neighbours, where
/// moving each as a whole keeps three identical dots.
const SMALL: f32 = 3.0;

/// How far fitting may squeeze the space between two stems: to this fraction
/// of what it was, and no further.
///
/// Two stems less than a pixel apart both round to the same pixel. Letting
/// them would flatten whatever is drawn between them to nothing, and a
/// closed outline with no width is not merely invisible: its edges double
/// back on themselves, the stroker's mitre at a half turn is a division by
/// zero, and the result was a black rectangle across the palette icon.
const MIN_SQUEEZE: f32 = 0.5;

/// A stem this close to the middle of the grid is the centre line.
const CENTRED: f32 = 0.01;

/// The angle between two directions, in radians, 0 to pi.
pub fn turn(a: Vec2, b: Vec2) -> f32 {
    (a.x * b.y - a.y * b.x).atan2(a.dot(b)).abs()
}

/// Where an icon has edges that run along an axis, in grid units, sorted.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stems {
    /// Coordinates of vertical edges.
    pub x: Vec<f32>,
    /// Coordinates of horizontal edges.
    pub y: Vec<f32>,
}

impl Stems {
    pub fn of(subpaths: &[Subpath]) -> Stems {
        let (mut x, mut y) = (Vec::new(), Vec::new());
        for subpath in subpaths {
            if subpath.is_dot() {
                // A dot is all edge: sharp only when it sits on a pixel.
                x.push(subpath.points[0].x);
                y.push(subpath.points[0].y);
                continue;
            }
            let bounds = egui::Rect::from_points(&subpath.points);
            if subpath.closed && bounds.width() <= SMALL && bounds.height() <= SMALL {
                x.push(bounds.center().x);
                y.push(bounds.center().y);
                continue;
            }
            scan(subpath, Axis::X, &mut x);
            scan(subpath, Axis::Y, &mut y);
        }
        Stems { x: merged(x), y: merged(y) }
    }
}

fn merged(mut values: Vec<f32>) -> Vec<f32> {
    values.sort_by(f32::total_cmp);
    let mut out: Vec<f32> = Vec::with_capacity(values.len());
    for value in values {
        if out.last().is_none_or(|last| value - last > MERGE) {
            out.push(value);
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
}

impl Axis {
    fn of(self, v: Vec2) -> f32 {
        match self {
            Axis::X => v.x,
            Axis::Y => v.y,
        }
    }
}

/// Find the coordinates along `axis` where `subpath` runs perpendicular to
/// it: long straight runs, and the extremes of curves.
fn scan(subpath: &Subpath, axis: Axis, out: &mut Vec<f32>) {
    let points = &subpath.points;
    let n = points.len();
    let count = if subpath.closed { n } else { n - 1 };
    if count == 0 {
        return;
    }
    let segment = |k: usize| points[(k + 1) % n] - points[k];
    let flat = |v: Vec2| axis.of(v).abs() <= FLAT;

    // A closed outline has no beginning, so give it one that does not fall in
    // the middle of a straight run: otherwise the run is seen as two short
    // ones, and the top of a rounded rectangle is not a stem.
    let offset =
        if subpath.closed { (0..count).find(|k| !flat(segment(*k))).unwrap_or(0) } else { 0 };
    let order: Vec<usize> = (0..count).map(|k| (k + offset) % count).collect();
    let segments: Vec<Vec2> = order.iter().map(|k| segment(*k)).collect();
    let neighbour = |i: isize| -> Option<Vec2> {
        if subpath.closed {
            Some(segments[i.rem_euclid(count as isize) as usize])
        } else {
            usize::try_from(i).ok().and_then(|i| segments.get(i).copied())
        }
    };
    let opposed = |a: Vec2, b: Vec2| axis.of(a) * axis.of(b) < 0.0;

    let mut i = 0;
    while i < count {
        let here = axis.of(points[order[i]].to_vec2());
        if !flat(segments[i]) {
            // A vertex where the path stops travelling one way along the axis
            // and starts travelling the other, without a corner: the side of
            // a circle.
            if let Some(before) = neighbour(i as isize - 1) {
                if !flat(before)
                    && opposed(before, segments[i])
                    && turn(before, segments[i]) < SMOOTH_TURN
                {
                    out.push(here);
                }
            }
            i += 1;
            continue;
        }

        let first = i;
        let mut length = 0.0;
        while i < count && flat(segments[i]) {
            length += segments[i].length();
            i += 1;
        }
        let stem = length >= MIN_STEM
            || match (neighbour(first as isize - 1), neighbour(i as isize)) {
                // A short flat between two halves of a curve is still the
                // extreme of that curve.
                (Some(before), Some(after)) => {
                    opposed(before, after)
                        && turn(before, segments[first]) < SMOOTH_TURN
                        && turn(segments[i - 1], after) < SMOOTH_TURN
                }
                _ => false,
            };
        if stem {
            out.push(here);
        }
    }
}

/// One axis of the fitting: where each grid coordinate goes, in pixels.
#[derive(Debug, Clone)]
pub struct Warp {
    centre: f32,
    scale: f32,
    /// Grid coordinate, and how far it is moved from where plain scaling
    /// would put it. Sorted by coordinate.
    knots: Vec<(f32, f32)>,
}

impl Warp {
    /// `centre` is the pixel coordinate of the middle of the grid, `scale` is
    /// pixels per grid unit and `width` is the stroke width in pixels.
    ///
    /// `centre` is expected to be a whole or a half pixel, which it is when
    /// the icon's box is a whole number of pixels on a whole-pixel origin.
    pub fn new(stems: &[f32], centre: f32, scale: f32, width: f32) -> Warp {
        let half = width / 2.0;
        let middle = GRID / 2.0;
        let on_centre = |stem: f32| (stem - middle).abs() < CENTRED;

        // What the other stems are measured from: the centre stem once it has
        // been made sharp, or failing one, the centre itself.
        let centre_stem = stems.iter().any(|stem| on_centre(*stem));
        let reference = if centre_stem { (centre - half).round() + half } else { centre };

        let mut knots: Vec<(f32, f32)> = Vec::with_capacity(stems.len());
        let mut previous: Option<(f32, f32)> = None;
        for &stem in stems {
            let offset = (stem - middle) * scale;
            let target = if on_centre(stem) {
                reference
            } else if centre_stem {
                // Drawn exactly as the centre stem is, a whole number of
                // pixels away.
                reference + offset.round()
            } else {
                // Put the edge of the stroke that faces away from the centre
                // on a pixel boundary. With a whole number of pixels of
                // stroke that makes both edges sharp; with a fraction it makes
                // the silhouette sharp and leaves the soft edge inside, where
                // it reads as weight.
                //
                // The distance is rounded, not the position, and the same
                // distance is used on both sides. Rounding the two positions
                // separately agrees with this except at an exact half, where
                // "to nearest" sends one side out and its mirror image in -
                // and exact halves are what a 24-unit grid at 12 or 16 pixels
                // is made of.
                let outer = reference + half;
                let distance = (outer + offset.abs()).round() - outer;
                reference + distance * offset.signum()
            };
            // Two stems may be rounded towards each other, but never onto or
            // past each other: the drawing may be squeezed, not flattened and
            // not folded.
            let natural = centre + offset;
            let target = match previous {
                Some((before, fitted)) => target.max(fitted + MIN_SQUEEZE * (natural - before)),
                None => target,
            };
            previous = Some((natural, target));
            knots.push((stem, target - natural));
        }
        Warp { centre, scale, knots }
    }

    /// No fitting: plain scaling about the centre.
    pub fn none(centre: f32, scale: f32) -> Warp {
        Warp { centre, scale, knots: Vec::new() }
    }

    /// The pixel coordinate of a grid coordinate.
    pub fn apply(&self, coordinate: f32) -> f32 {
        self.centre + (coordinate - GRID / 2.0) * self.scale + self.shift(coordinate)
    }

    fn shift(&self, coordinate: f32) -> f32 {
        let (Some(first), Some(last)) = (self.knots.first(), self.knots.last()) else {
            return 0.0;
        };
        if coordinate <= first.0 {
            return first.1;
        }
        if coordinate >= last.0 {
            return last.1;
        }
        for pair in self.knots.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if coordinate <= b.0 {
                let t = (coordinate - a.0) / (b.0 - a.0);
                return a.1 + (b.1 - a.1) * t;
            }
        }
        last.1
    }
}

#[cfg(test)]
mod tests {
    use super::super::svg;
    use super::*;

    fn stems(body: &str) -> Stems {
        let svg = format!(r#"<svg viewBox="0 0 24 24" fill="none">{body}</svg>"#);
        Stems::of(&svg::parse(&svg).expect("a test drawing"))
    }

    fn close(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.03)
    }

    /// A circle has no straight edge anywhere, and it is the shape that most
    /// needs fitting: its four extremes are where the stroke runs along the
    /// pixel grid. They are found as the points where the outline turns back,
    /// smoothly.
    #[test]
    fn a_circle_has_a_stem_at_each_extreme() {
        let found = stems(r#"<circle cx="12" cy="12" r="10" />"#);
        assert!(close(&found.x, &[2.0, 22.0]), "{:?}", found.x);
        assert!(close(&found.y, &[2.0, 22.0]), "{:?}", found.y);

        // The same circle as Lucide draws it in a path, starting from an
        // angle that is not a quarter point.
        let found = stems(r#"<path d="M21.801 10A10 10 0 1 1 17 3.335" />"#);
        assert!(found.x.iter().any(|x| (x - 2.0).abs() < 0.03), "{:?}", found.x);
        assert!(found.y.iter().any(|y| (y - 22.0).abs() < 0.03), "{:?}", found.y);
    }

    /// The tip of a chevron is an extreme too, and must be left alone: there
    /// is no sharp place to put a point, and moving it alters the angle of
    /// both arms. Nor are the ends of a diagonal stems.
    #[test]
    fn corners_and_diagonals_are_not_stems() {
        let found = stems(r#"<path d="m6 9 6 6 6-6" />"#);
        assert_eq!(found, Stems::default());
        let found = stems(r#"<path d="M20 6 9 17l-5-5" />"#);
        assert_eq!(found, Stems::default());
    }

    /// The straight sides of a rounded rectangle, including the one the
    /// outline starts and ends in the middle of.
    #[test]
    fn a_rounded_rectangle_has_a_stem_on_each_side() {
        let found = stems(r#"<rect width="18" height="14" x="3" y="5" rx="2" />"#);
        assert!(close(&found.x, &[3.0, 21.0]), "{:?}", found.x);
        assert!(close(&found.y, &[5.0, 19.0]), "{:?}", found.y);
    }

    /// `plus.svg`: each bar is a stem across its width and nothing along its
    /// length, because the end of a line is a cap, not an edge.
    #[test]
    fn a_line_is_a_stem_across_and_not_along() {
        let found = stems(r#"<path d="M5 12h14" /><path d="M12 5v14" />"#);
        assert_eq!(found.x, [12.0]);
        assert_eq!(found.y, [12.0]);
    }

    /// A dot is fitted in both directions, or the bullets of a list are three
    /// different shades of grey. So is anything small and closed, as one
    /// object: `ellipsis.svg` draws its pips as circles of radius one, and
    /// fitted side by side their four edges would round to three different
    /// widths.
    #[test]
    fn a_dot_is_a_stem_both_ways() {
        let found = stems(r#"<path d="M3 5h.01" />"#);
        assert!(close(&found.x, &[3.005]) && close(&found.y, &[5.0]), "{found:?}");

        let found = stems(
            r#"<circle cx="12" cy="12" r="1" /><circle cx="19" cy="12" r="1" /><circle cx="5" cy="12" r="1" />"#,
        );
        assert!(close(&found.x, &[5.0, 12.0, 19.0]) && close(&found.y, &[12.0]), "{found:?}");
    }

    /// At 16 pixels with a one-pixel stroke, the commonest case there is:
    /// every stem's stroke must cover whole pixels, which for a one-pixel
    /// stroke means its centre is on a half.
    #[test]
    fn stems_land_on_whole_pixels() {
        let scale = 16.0 / GRID;
        // No centre stem: a circle.
        let warp = Warp::new(&[2.0, 22.0], 8.0, scale, 1.0);
        assert!(close(&[warp.apply(2.0), warp.apply(22.0)], &[1.5, 14.5]));
        // The middle is where it was: the circle is still centred.
        assert!(close(&[warp.apply(12.0)], &[8.0]));

        // A two-pixel stroke on a 2x display covers whole pixels when its
        // centre is on a boundary.
        let warp = Warp::new(&[2.0, 22.0], 16.0, 32.0 / GRID, 2.0);
        assert!(close(&[warp.apply(2.0), warp.apply(22.0)], &[3.0, 29.0]));
    }

    /// The reason stems are rounded by their distance from the centre. Two
    /// boxes side by side (`layout-grid.svg`): rounded one stem at a time,
    /// the left box came out four pixels wide and the right one five.
    #[test]
    fn a_symmetric_icon_stays_symmetric() {
        for size in [12.0_f32, 14.0, 16.0, 20.0, 24.0, 32.0] {
            for pixels_per_point in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
                // As the painter does it: a box of whole pixels.
                let pixels = (size * pixels_per_point).round();
                let width = (1.5 * size / GRID).max(1.0) * pixels_per_point;
                let warp = Warp::new(&[3.0, 10.0, 14.0, 21.0], pixels / 2.0, pixels / GRID, width);
                let left = warp.apply(10.0) - warp.apply(3.0);
                let right = warp.apply(21.0) - warp.apply(14.0);
                assert!(
                    (left - right).abs() < 1e-3,
                    "{size} at {pixels_per_point}x: boxes of {left} and {right} pixels"
                );

                // And with a rule down the middle, as `columns-2.svg` has.
                let warp = Warp::new(&[3.0, 12.0, 21.0], pixels / 2.0, pixels / GRID, width);
                let left = warp.apply(12.0) - warp.apply(3.0);
                let right = warp.apply(21.0) - warp.apply(12.0);
                assert!(
                    (left - right).abs() < 1e-3,
                    "{size} at {pixels_per_point}x: halves of {left} and {right} pixels"
                );
            }
        }
    }

    /// `list.svg`, whose three rules are the centre line and one either side.
    /// The centre rule cannot be centred and sharp at once; it is made sharp,
    /// and the other two are measured from it, so the gaps stay equal.
    #[test]
    fn a_centre_stem_is_sharp_and_the_rest_keep_their_spacing() {
        let warp = Warp::new(&[5.0, 12.0, 19.0], 8.0, 16.0 / GRID, 1.0);
        let rows = [warp.apply(5.0), warp.apply(12.0), warp.apply(19.0)];
        assert!(close(&rows, &[3.5, 8.5, 13.5]), "{rows:?}");
    }

    /// Fitting squeezes; it never folds and never flattens. Whatever the
    /// stems - these include three pairs closer than a pixel at most sizes -
    /// a coordinate to the right of another stays strictly to the right of
    /// it, by at least half the distance it had, and nothing moves far.
    ///
    /// "Strictly" is the part that was learnt the hard way. Two edges of a
    /// small filled circle rounded onto the same pixel column, the circle
    /// became a line drawn there and back, and `epaint` mitred the half turn
    /// at each end into a black rectangle.
    #[test]
    fn the_fitting_is_monotonic_and_small() {
        let stems = [1.0, 2.0, 2.4, 11.6, 12.0, 12.3, 20.0, 22.0, 23.0];
        for pixels in [10.0_f32, 14.0, 16.0, 17.5, 20.0, 25.0, 32.0, 48.0, 96.0] {
            for width in [1.0_f32, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0] {
                let scale = pixels / GRID;
                let fitted = Warp::new(&stems, pixels / 2.0, scale, width);
                let plain = Warp::none(pixels / 2.0, scale);
                let mut previous = fitted.apply(-0.1);
                for step in 0..=240 {
                    let coordinate = step as f32 / 10.0;
                    let at = fitted.apply(coordinate);
                    assert!(
                        at - previous >= MIN_SQUEEZE * 0.1 * scale - 1e-3,
                        "flattened at {coordinate}: {previous} then {at} ({pixels}px)"
                    );
                    previous = at;
                    let moved = (at - plain.apply(coordinate)).abs();
                    assert!(moved <= 1.5, "{coordinate} moved {moved}px at {pixels}px");
                }
            }
        }
    }
}
