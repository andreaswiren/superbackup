//! The floating panel: the one piece of the shell every panel shares.
//!
//! The window is a single dark shell (`bg_rail`) with the top bar, the sidebar
//! and the status bar drawn straight onto it, and content sits in rounded
//! panels that float on it (`design/redesign/SPEC.md` §1). There are at most
//! three — the content panel, the terminal dock and the cheatsheet — and all
//! three are the same rectangle: `bg_canvas`, a one-pixel `border_subtle`
//! hairline, radius 10.
//!
//! # Why a panel is painted twice
//!
//! egui clips to rectangles. A list that scrolls to the bottom of a rounded
//! panel therefore paints its last row into the panel's square corners, and
//! the radius shows a sliver of table poking through it. There is no rounded
//! clip to ask for, so the corners are repaired afterwards instead:
//!
//! 1. [`begin`] fills the panel, before its contents are laid out;
//! 2. the contents paint, clipped to the panel's bounding rectangle;
//! 3. [`finish`] paints the four corners back to the shell colour and draws
//!    the hairline on top of everything.
//!
//! Anything that wants to be a panel calls the two functions around its
//! contents and gets the same corners as the others.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

use super::theme::{radius, Tokens};

/// How many straight segments stand in for a quarter circle of radius 10.
/// Eight is past the point where the eye finds a corner at 2× scale, and the
/// hairline drawn over the join hides what is left.
const ARC_STEPS: usize = 8;

/// Fill a panel. Call before laying out what goes in it.
pub fn begin(painter: &Painter, rect: Rect, t: &Tokens) {
    painter.rect_filled(rect, radius::PANEL, t.bg_canvas);
}

/// Repair the corners and draw the hairline. Call after the contents.
pub fn finish(painter: &Painter, rect: Rect, t: &Tokens) {
    let r = f32::from(radius::PANEL.nw);
    for (corner, sx, sy) in [
        (rect.left_top(), 1.0, 1.0),
        (rect.right_top(), -1.0, 1.0),
        (rect.right_bottom(), -1.0, -1.0),
        (rect.left_bottom(), 1.0, -1.0),
    ] {
        painter.add(corner_mask(corner, sx, sy, r, t.bg_rail));
    }
    painter.rect_stroke(
        rect,
        radius::PANEL,
        Stroke::new(1.0_f32, t.border_subtle),
        StrokeKind::Inside,
    );
}

/// The part of a square corner that lies outside its rounding: the square
/// `r × r` at `corner`, less the quarter disc. `sx`, `sy` point from the
/// corner into the rectangle.
///
/// Built as a triangle fan from the corner itself. The shape is not convex —
/// its long side is the inside of an arc — but every point of it can see the
/// corner, so a fan from there covers it exactly and nothing else.
fn corner_mask(corner: Pos2, sx: f32, sy: f32, r: f32, fill: Color32) -> Shape {
    let centre = Pos2::new(corner.x + sx * r, corner.y + sy * r);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(corner, fill);
    for step in 0..=ARC_STEPS {
        let angle = std::f32::consts::FRAC_PI_2 * step as f32 / ARC_STEPS as f32;
        // From the point where the arc meets the horizontal edge, round to
        // the point where it meets the vertical one.
        let point = Pos2::new(centre.x - sx * r * angle.sin(), centre.y - sy * r * angle.cos());
        mesh.colored_vertex(point, fill);
    }
    for step in 0..ARC_STEPS as u32 {
        mesh.add_triangle(0, step + 1, step + 2);
    }
    Shape::mesh(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask_points(sx: f32, sy: f32) -> Vec<Pos2> {
        let corner = Pos2::new(100.0, 50.0);
        match corner_mask(corner, sx, sy, 10.0, Color32::PLACEHOLDER) {
            Shape::Mesh(mesh) => mesh.vertices.iter().map(|v| v.pos).collect(),
            other => panic!("a corner mask is a mesh, not {other:?}"),
        }
    }

    /// The mask has to stay inside the corner's own square, or it paints over
    /// the panel's edge and content; and its arc has to lie on the rounding,
    /// or a sliver of what it was meant to hide survives.
    #[test]
    fn a_corner_mask_covers_the_corner_and_nothing_inside_the_rounding() {
        for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
            let points = mask_points(sx, sy);
            let corner = points[0];
            let centre = Pos2::new(corner.x + sx * 10.0, corner.y + sy * 10.0);
            assert_eq!(points.len(), ARC_STEPS + 2);
            for point in &points[1..] {
                let inside_square =
                    (point.x - corner.x) * sx >= -1e-3 && (point.x - corner.x) * sx <= 10.0 + 1e-3;
                assert!(inside_square, "{point:?} left the corner square");
                assert!((point.y - corner.y) * sy >= -1e-3 && (point.y - corner.y) * sy <= 10.001);
                assert!((point.distance(centre) - 10.0).abs() < 1e-3, "{point:?} is off the arc");
            }
            // The arc runs from one edge of the rectangle to the other.
            assert!((points[1].y - corner.y).abs() < 1e-3, "starts on the horizontal edge");
            let last = points[points.len() - 1];
            assert!((last.x - corner.x).abs() < 1e-3, "ends on the vertical edge");
        }
    }
}
