//! How a tab's panes share its space.
//!
//! A tab is a tree. A leaf is a pane; a branch divides its space between two
//! children, side by side or one above the other, at a ratio the user can
//! drag. Splitting a pane replaces its leaf with a branch holding it and the
//! new pane; closing one replaces its parent with its sibling.
//!
//! The design allows five shapes and no others: one pane; two side by side;
//! two stacked; three, where one of two is split again *the other way*; and
//! four as a two-by-two grid. In terms of the tree that is one rule — a pane
//! directly under the root may only be split across the root's direction,
//! and a pane any deeper may not be split at all — and [`Node::can_split`] is
//! that rule. Three shells in a row, each a third of the width, is the shape
//! it exists to prevent: at the dock's usual size none of them could show an
//! eighty-column line.
//!
//! Everything here is arithmetic on rectangles, with no window and no shell,
//! so the rules are tested as arithmetic.

use egui::{Pos2, Rect, Vec2};

pub type PaneId = u64;

/// The most panes one tab holds.
pub const MAX_PANES: usize = 4;

/// The line between two panes.
pub const DIVIDER: f32 = 1.0;
/// How much of the screen answers to a drag of that line.
pub const DIVIDER_HIT: f32 = 7.0;

/// The smallest a pane may be made by splitting.
pub const MIN_PANE: Vec2 = Vec2::new(240.0, 96.0);

/// How lopsided a split may be dragged.
const MIN_RATIO: f32 = 0.15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// Left and right.
    SideBySide,
    /// Top and bottom.
    Stacked,
}

/// Why a pane cannot be split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The tab already has four panes.
    Full,
    /// The result would be a shape the design does not allow.
    Shape,
    /// One of the two halves would be too small to use.
    NoRoom,
    /// The pane is not in this tab.
    Missing,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Leaf(PaneId),
    Split {
        axis: Axis,
        /// The first child's share of the space, 0–1.
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}

/// A draggable boundary between two halves of a split.
#[derive(Debug, Clone, PartialEq)]
pub struct Divider {
    /// Which split this is: the turns taken from the root, `false` for first.
    pub path: Vec<bool>,
    pub axis: Axis,
    /// The line itself.
    pub rect: Rect,
    /// The whole split's extent along its axis: where it starts and how long
    /// it is. A pointer position is turned back into a ratio with these.
    pub start: f32,
    pub length: f32,
}

impl Divider {
    /// The ratio that puts this divider under `pointer`.
    pub fn ratio_at(&self, pointer: Pos2) -> f32 {
        let along = match self.axis {
            Axis::SideBySide => pointer.x,
            Axis::Stacked => pointer.y,
        };
        if self.length <= DIVIDER {
            return 0.5;
        }
        ((along - self.start - DIVIDER / 2.0) / (self.length - DIVIDER))
            .clamp(MIN_RATIO, 1.0 - MIN_RATIO)
    }

    /// The area that answers to the pointer: the line and a little either
    /// side, because a one-pixel target is not a target.
    pub fn hit_rect(&self) -> Rect {
        let grow = (DIVIDER_HIT - DIVIDER) / 2.0;
        match self.axis {
            Axis::SideBySide => self.rect.expand2(Vec2::new(grow, 0.0)),
            Axis::Stacked => self.rect.expand2(Vec2::new(0.0, grow)),
        }
    }
}

impl Node {
    pub fn count(&self) -> usize {
        match self {
            Node::Leaf(_) => 1,
            Node::Split { first, second, .. } => first.count() + second.count(),
        }
    }

    /// The panes, in reading order.
    pub fn leaves(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect(&self, out: &mut Vec<PaneId>) {
        match self {
            Node::Leaf(id) => out.push(*id),
            Node::Split { first, second, .. } => {
                first.collect(out);
                second.collect(out);
            }
        }
    }

    pub fn contains(&self, id: PaneId) -> bool {
        self.depth_of(id).is_some()
    }

    /// How many splits lie between the root and `id`.
    fn depth_of(&self, id: PaneId) -> Option<usize> {
        match self {
            Node::Leaf(leaf) => (*leaf == id).then_some(0),
            Node::Split { first, second, .. } => {
                first.depth_of(id).or_else(|| second.depth_of(id)).map(|depth| depth + 1)
            }
        }
    }

    /// Whether `target` may be split along `axis`, given that the tab is
    /// drawn in `area`.
    pub fn can_split(&self, target: PaneId, axis: Axis, area: Rect) -> Result<(), Refusal> {
        let depth = self.depth_of(target).ok_or(Refusal::Missing)?;
        if self.count() >= MAX_PANES {
            return Err(Refusal::Full);
        }
        let allowed = match (depth, self) {
            (0, _) => true,
            (1, Node::Split { axis: root, .. }) => *root != axis,
            _ => false,
        };
        if !allowed {
            return Err(Refusal::Shape);
        }
        let rect = self.rects(area).into_iter().find(|(id, _)| *id == target).map(|(_, rect)| rect);
        let Some(rect) = rect else {
            return Err(Refusal::Missing);
        };
        let half = match axis {
            Axis::SideBySide => Vec2::new((rect.width() - DIVIDER) / 2.0, rect.height()),
            Axis::Stacked => Vec2::new(rect.width(), (rect.height() - DIVIDER) / 2.0),
        };
        if half.x < MIN_PANE.x || half.y < MIN_PANE.y {
            return Err(Refusal::NoRoom);
        }
        Ok(())
    }

    /// Divide `target`'s space between it and `new`. The caller has asked
    /// [`Node::can_split`]; this checks only what would corrupt the tree.
    pub fn split(&mut self, target: PaneId, axis: Axis, new: PaneId) -> bool {
        if self.count() >= MAX_PANES || self.contains(new) {
            return false;
        }
        self.split_leaf(target, axis, new)
    }

    fn split_leaf(&mut self, target: PaneId, axis: Axis, new: PaneId) -> bool {
        match self {
            Node::Leaf(id) if *id == target => {
                *self = Node::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(Node::Leaf(target)),
                    second: Box::new(Node::Leaf(new)),
                };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { first, second, .. } => {
                first.split_leaf(target, axis, new) || second.split_leaf(target, axis, new)
            }
        }
    }

    /// The tree without `target`: its sibling takes its place. `None` when
    /// `target` was the only pane.
    pub fn without(self, target: PaneId) -> Option<Node> {
        match self {
            Node::Leaf(id) if id == target => None,
            leaf @ Node::Leaf(_) => Some(leaf),
            Node::Split { axis, ratio, first, second } => {
                match (first.without(target), second.without(target)) {
                    (Some(first), Some(second)) => Some(Node::Split {
                        axis,
                        ratio,
                        first: Box::new(first),
                        second: Box::new(second),
                    }),
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (None, None) => None,
                }
            }
        }
    }

    /// The pane that should take the focus when `closing` goes.
    pub fn neighbour_of(&self, closing: PaneId) -> Option<PaneId> {
        let leaves = self.leaves();
        let at = leaves.iter().position(|id| *id == closing)?;
        if at > 0 {
            leaves.get(at - 1).copied()
        } else {
            leaves.get(1).copied()
        }
    }

    /// The pane reached by moving from `from` in a direction: the nearest one
    /// whose rectangle lies that way, judged from centre to centre.
    pub fn towards(&self, from: PaneId, direction: Vec2, area: Rect) -> Option<PaneId> {
        let rects = self.rects(area);
        let origin = rects.iter().find(|(id, _)| *id == from)?.1.center();
        rects
            .iter()
            .filter(|(id, _)| *id != from)
            .filter_map(|(id, rect)| {
                let offset = rect.center() - origin;
                let along = offset.dot(direction);
                let across = (offset - direction * along).length();
                // It has to be that way more than it is sideways.
                (along > 1.0 && along >= across).then_some((*id, along + across))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    fn halves(axis: Axis, ratio: f32, rect: Rect) -> (Rect, Rect, Rect) {
        let ratio = ratio.clamp(MIN_RATIO, 1.0 - MIN_RATIO);
        match axis {
            Axis::SideBySide => {
                let usable = (rect.width() - DIVIDER).max(0.0);
                let split = rect.left() + (usable * ratio).round();
                let after = (split + DIVIDER).min(rect.right());
                (
                    Rect::from_min_max(rect.min, Pos2::new(split, rect.bottom())),
                    Rect::from_min_max(
                        Pos2::new(split, rect.top()),
                        Pos2::new(after, rect.bottom()),
                    ),
                    Rect::from_min_max(Pos2::new(after, rect.top()), rect.max),
                )
            }
            Axis::Stacked => {
                let usable = (rect.height() - DIVIDER).max(0.0);
                let split = rect.top() + (usable * ratio).round();
                let after = (split + DIVIDER).min(rect.bottom());
                (
                    Rect::from_min_max(rect.min, Pos2::new(rect.right(), split)),
                    Rect::from_min_max(
                        Pos2::new(rect.left(), split),
                        Pos2::new(rect.right(), after),
                    ),
                    Rect::from_min_max(Pos2::new(rect.left(), after), rect.max),
                )
            }
        }
    }

    /// Where each pane is drawn within `rect`.
    pub fn rects(&self, rect: Rect) -> Vec<(PaneId, Rect)> {
        let mut out = Vec::new();
        self.place(rect, &mut out);
        out
    }

    fn place(&self, rect: Rect, out: &mut Vec<(PaneId, Rect)>) {
        match self {
            Node::Leaf(id) => out.push((*id, rect)),
            Node::Split { axis, ratio, first, second } => {
                let (a, _, b) = Node::halves(*axis, *ratio, rect);
                first.place(a, out);
                second.place(b, out);
            }
        }
    }

    /// The boundaries that can be dragged.
    pub fn dividers(&self, rect: Rect) -> Vec<Divider> {
        let mut out = Vec::new();
        self.divide(rect, &mut Vec::new(), &mut out);
        out
    }

    fn divide(&self, rect: Rect, path: &mut Vec<bool>, out: &mut Vec<Divider>) {
        if let Node::Split { axis, ratio, first, second } = self {
            let (a, bar, b) = Node::halves(*axis, *ratio, rect);
            let (start, length) = match axis {
                Axis::SideBySide => (rect.left(), rect.width()),
                Axis::Stacked => (rect.top(), rect.height()),
            };
            out.push(Divider { path: path.clone(), axis: *axis, rect: bar, start, length });
            path.push(false);
            first.divide(a, path, out);
            path.pop();
            path.push(true);
            second.divide(b, path, out);
            path.pop();
        }
    }

    /// Set the ratio of the split at `path`.
    pub fn set_ratio(&mut self, path: &[bool], new_ratio: f32) {
        if let Node::Split { ratio, first, second, .. } = self {
            match path.split_first() {
                None => *ratio = new_ratio.clamp(MIN_RATIO, 1.0 - MIN_RATIO),
                Some((false, rest)) => first.set_ratio(rest, new_ratio),
                Some((true, rest)) => second.set_ratio(rest, new_ratio),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rect {
        Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(801.0, 401.0))
    }

    #[test]
    fn one_pane_has_the_whole_space() {
        let tree = Node::Leaf(1);
        assert_eq!(tree.rects(area()), vec![(1, area())]);
        assert!(tree.dividers(area()).is_empty());
    }

    #[test]
    fn splitting_side_by_side_gives_each_half_the_width_less_the_divider() {
        let mut tree = Node::Leaf(1);
        assert!(tree.split(1, Axis::SideBySide, 2));
        let rects = tree.rects(area());
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].1.width(), 400.0);
        assert_eq!(rects[1].1.width(), 400.0);
        assert_eq!(rects[1].1.left() - rects[0].1.right(), DIVIDER);
        assert_eq!(rects[0].1.height(), area().height());
    }

    #[test]
    fn splitting_stacked_divides_the_height() {
        let mut tree = Node::Leaf(1);
        assert!(tree.split(1, Axis::Stacked, 2));
        let rects = tree.rects(area());
        assert_eq!(rects[0].1.height(), 200.0);
        assert_eq!(rects[1].1.top() - rects[0].1.bottom(), DIVIDER);
        assert_eq!(rects[1].1.bottom(), area().bottom());
    }

    /// The five shapes the design allows, reached the only ways they can be.
    #[test]
    fn the_allowed_shapes_are_one_two_three_and_a_grid() {
        let big = Rect::from_min_size(Pos2::ZERO, Vec2::new(2_000.0, 1_000.0));
        let mut tree = Node::Leaf(1);
        assert_eq!(tree.can_split(1, Axis::SideBySide, big), Ok(()));
        assert_eq!(tree.can_split(1, Axis::Stacked, big), Ok(()));
        tree.split(1, Axis::SideBySide, 2);

        // Two side by side: each may be split the other way, and only so.
        assert_eq!(tree.can_split(1, Axis::SideBySide, big), Err(Refusal::Shape));
        assert_eq!(tree.can_split(2, Axis::SideBySide, big), Err(Refusal::Shape));
        assert_eq!(tree.can_split(2, Axis::Stacked, big), Ok(()));
        tree.split(2, Axis::Stacked, 3);

        // Three: the halves of the split half are as deep as panes go.
        assert_eq!(tree.can_split(2, Axis::SideBySide, big), Err(Refusal::Shape));
        assert_eq!(tree.can_split(3, Axis::Stacked, big), Err(Refusal::Shape));
        assert_eq!(tree.can_split(1, Axis::Stacked, big), Ok(()));
        tree.split(1, Axis::Stacked, 4);

        // Four, as a grid; and that is all.
        assert_eq!(tree.leaves(), vec![1, 4, 2, 3]);
        for pane in [1, 2, 3, 4] {
            assert_eq!(tree.can_split(pane, Axis::Stacked, big), Err(Refusal::Full));
        }
        let before = tree.clone();
        assert!(!tree.split(4, Axis::SideBySide, 5));
        assert_eq!(tree, before);
    }

    #[test]
    fn a_split_that_would_leave_a_pane_too_small_to_use_is_refused() {
        let tree = Node::Leaf(1);
        let narrow = Rect::from_min_size(Pos2::ZERO, Vec2::new(470.0, 400.0));
        assert_eq!(tree.can_split(1, Axis::SideBySide, narrow), Err(Refusal::NoRoom));
        assert_eq!(tree.can_split(1, Axis::Stacked, narrow), Ok(()));
        let short = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 180.0));
        assert_eq!(tree.can_split(1, Axis::Stacked, short), Err(Refusal::NoRoom));
        assert_eq!(tree.can_split(1, Axis::SideBySide, short), Ok(()));
    }

    #[test]
    fn splitting_a_pane_that_is_not_there_changes_nothing() {
        let mut tree = Node::Leaf(1);
        assert_eq!(tree.can_split(9, Axis::SideBySide, area()), Err(Refusal::Missing));
        assert!(!tree.split(9, Axis::SideBySide, 2));
        assert_eq!(tree, Node::Leaf(1));
    }

    #[test]
    fn closing_a_pane_gives_its_space_to_its_sibling() {
        let mut tree = Node::Leaf(1);
        tree.split(1, Axis::SideBySide, 2);
        tree.split(2, Axis::Stacked, 3);
        let tree = tree.without(2).expect("two panes remain");
        assert_eq!(tree.leaves(), vec![1, 3]);
        let rects = tree.rects(area());
        assert_eq!(rects[1].1.height(), area().height(), "pane 3 did not grow into the space");
    }

    #[test]
    fn closing_the_last_pane_leaves_no_tree() {
        assert_eq!(Node::Leaf(1).without(1), None);
    }

    #[test]
    fn the_panes_tile_the_space_with_no_overlap() {
        let mut tree = Node::Leaf(1);
        tree.split(1, Axis::SideBySide, 2);
        tree.split(1, Axis::Stacked, 3);
        tree.split(2, Axis::Stacked, 4);
        let rects = tree.rects(area());
        for (i, (_, a)) in rects.iter().enumerate() {
            assert!(area().contains_rect(*a));
            assert!(a.width() > 0.0 && a.height() > 0.0);
            for (_, b) in rects.iter().skip(i + 1) {
                assert!(!a.intersects(b.shrink(0.01)), "{a:?} overlaps {b:?}");
            }
        }
        assert_eq!(tree.dividers(area()).len(), 3);
    }

    #[test]
    fn dragging_a_divider_moves_that_split_and_only_that_one() {
        let mut tree = Node::Leaf(1);
        tree.split(1, Axis::SideBySide, 2);
        tree.split(2, Axis::Stacked, 3);
        let dividers = tree.dividers(area());
        let inner = dividers.iter().find(|d| d.axis == Axis::Stacked).expect("the inner split");
        assert_eq!(inner.path, vec![true]);

        let pointer = Pos2::new(600.0, inner.start + inner.length * 0.25);
        let ratio = inner.ratio_at(pointer);
        tree.set_ratio(&inner.path, ratio);

        let rects = tree.rects(area());
        assert_eq!(rects[0].1.width(), 400.0, "the outer split moved");
        let moved = tree.dividers(area());
        let bar = &moved.iter().find(|d| d.axis == Axis::Stacked).expect("still there").rect;
        assert!((bar.center().y - pointer.y).abs() <= 1.0, "the divider is not under the pointer");
    }

    #[test]
    fn a_divider_cannot_be_dragged_until_a_pane_disappears() {
        let mut tree = Node::Leaf(1);
        tree.split(1, Axis::SideBySide, 2);
        let divider = tree.dividers(area()).remove(0);
        tree.set_ratio(&divider.path, divider.ratio_at(Pos2::new(-5_000.0, 0.0)));
        let rects = tree.rects(area());
        assert!(rects[0].1.width() >= 100.0, "{:?}", rects[0].1);
        tree.set_ratio(&divider.path, divider.ratio_at(Pos2::new(50_000.0, 0.0)));
        let rects = tree.rects(area());
        assert!(rects[1].1.width() >= 100.0, "{:?}", rects[1].1);
    }

    #[test]
    fn the_line_is_one_pixel_and_the_target_is_seven() {
        let mut tree = Node::Leaf(1);
        tree.split(1, Axis::SideBySide, 2);
        let divider = tree.dividers(area()).remove(0);
        assert_eq!(divider.rect.width(), DIVIDER);
        assert_eq!(divider.hit_rect().width(), DIVIDER_HIT);
        assert_eq!(divider.hit_rect().height(), area().height());
    }

    #[test]
    fn the_focus_goes_to_the_pane_that_inherits_the_space() {
        let mut tree = Node::Leaf(1);
        tree.split(1, Axis::SideBySide, 2);
        tree.split(2, Axis::Stacked, 3);
        assert_eq!(tree.neighbour_of(3), Some(2));
        assert_eq!(tree.neighbour_of(1), Some(2));
        assert_eq!(Node::Leaf(1).neighbour_of(1), None);
    }

    /// Alt and an arrow: the pane that way, or nothing if there is none.
    #[test]
    fn moving_the_focus_goes_to_the_pane_in_that_direction() {
        // 1 | 2
        // 4 | 3
        let mut tree = Node::Leaf(1);
        tree.split(1, Axis::SideBySide, 2);
        tree.split(2, Axis::Stacked, 3);
        tree.split(1, Axis::Stacked, 4);
        let right = Vec2::new(1.0, 0.0);
        let down = Vec2::new(0.0, 1.0);
        assert_eq!(tree.towards(1, right, area()), Some(2));
        assert_eq!(tree.towards(1, down, area()), Some(4));
        assert_eq!(tree.towards(3, -right, area()), Some(4));
        assert_eq!(tree.towards(3, -down, area()), Some(2));
        assert_eq!(tree.towards(1, -right, area()), None);
        assert_eq!(tree.towards(4, down, area()), None);
    }

    /// A space too small to divide must still produce rectangles that can be
    /// handed to a painter.
    #[test]
    fn a_space_smaller_than_a_divider_does_not_produce_inside_out_rectangles() {
        let mut tree = Node::Leaf(1);
        tree.split(1, Axis::SideBySide, 2);
        tree.split(1, Axis::Stacked, 3);
        let tiny = Rect::from_min_size(Pos2::ZERO, Vec2::new(0.5, 0.25));
        for (_, rect) in tree.rects(tiny) {
            assert!(rect.width() >= 0.0 && rect.height() >= 0.0, "{rect:?}");
            assert!(rect.min.x.is_finite() && rect.max.y.is_finite());
        }
    }
}
