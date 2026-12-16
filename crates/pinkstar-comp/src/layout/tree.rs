// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Binary tiling tree.

use super::{neighbor, Direction, Rect, WindowHandle};

/// The smallest size each window works with; missing ones have none.
pub type Minimums<W> = Vec<(W, (i32, i32))>;

fn need<W: WindowHandle>(least: &Minimums<W>, w: W) -> (i32, i32) {
    least
        .iter()
        .find(|(x, _)| *x == w)
        .map_or((0, 0), |(_, size)| *size)
}

/// Orientation of a split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    /// Children side by side (left | right).
    Horizontal,
    /// Children stacked (top / bottom).
    Vertical,
}

impl Axis {
    pub fn of(dir: Direction) -> Axis {
        match dir {
            Direction::Left | Direction::Right => Axis::Horizontal,
            Direction::Up | Direction::Down => Axis::Vertical,
        }
    }
}

/// Smallest and largest share a child may get.
const MIN_RATIO: f32 = 0.1;
const MAX_RATIO: f32 = 0.9;

/// Path from the root to a node: `false` = first child, `true` = second.
pub type NodePath = Vec<bool>;

/// The gap between two children of a split, for resizing with the mouse.
#[derive(Debug, Clone, PartialEq)]
pub struct Divider {
    /// Path of the split node.
    pub path: NodePath,
    pub axis: Axis,
    /// The area between the two children (the gap), in logical pixels.
    pub rect: Rect,
    /// The area of the whole split, to convert a pointer position to a ratio.
    pub parent: Rect,
    pub ratio: f32,
}

#[derive(Debug, Clone, PartialEq)]
enum Node<W> {
    Leaf(W),
    Split {
        axis: Axis,
        ratio: f32,
        children: Box<[Node<W>; 2]>,
    },
}

impl<W: WindowHandle> Node<W> {
    fn contains(&self, w: W) -> bool {
        match self {
            Node::Leaf(x) => *x == w,
            Node::Split { children, .. } => children.iter().any(|c| c.contains(w)),
        }
    }

    fn collect(&self, out: &mut Vec<W>) {
        match self {
            Node::Leaf(w) => out.push(*w),
            Node::Split { children, .. } => {
                for c in children.iter() {
                    c.collect(out);
                }
            }
        }
    }

    /// The smallest size everything below works with.
    fn minimum(&self, gap: i32, least: &Minimums<W>) -> (i32, i32) {
        match self {
            Node::Leaf(w) => need(least, *w),
            Node::Split { axis, children, .. } => {
                let (a, b) = (
                    children[0].minimum(gap, least),
                    children[1].minimum(gap, least),
                );
                match axis {
                    Axis::Horizontal => (a.0 + gap + b.0, a.1.max(b.1)),
                    Axis::Vertical => (a.0.max(b.0), a.1 + gap + b.1),
                }
            }
        }
    }

    fn arrange(&self, rect: Rect, gap: i32, least: &Minimums<W>, out: &mut Vec<(W, Rect)>) {
        match self {
            Node::Leaf(w) => out.push((*w, rect)),
            Node::Split {
                axis,
                ratio,
                children,
            } => {
                let (a, b) = split_rect(rect, *axis, *ratio, gap, room(children, gap, least));
                children[0].arrange(a, gap, least, out);
                children[1].arrange(b, gap, least, out);
            }
        }
    }

    fn dividers(
        &self,
        rect: Rect,
        gap: i32,
        least: &Minimums<W>,
        path: &mut NodePath,
        out: &mut Vec<Divider>,
    ) {
        if let Node::Split {
            axis,
            ratio,
            children,
        } = self
        {
            let (a, b) = split_rect(rect, *axis, *ratio, gap, room(children, gap, least));
            let between = match axis {
                Axis::Horizontal => Rect::new(a.right(), rect.y, b.x - a.right(), rect.h),
                Axis::Vertical => Rect::new(rect.x, a.bottom(), rect.w, b.y - a.bottom()),
            };
            out.push(Divider {
                path: path.clone(),
                axis: *axis,
                rect: between,
                parent: rect,
                ratio: *ratio,
            });
            path.push(false);
            children[0].dividers(a, gap, least, path, out);
            path.pop();
            path.push(true);
            children[1].dividers(b, gap, least, path, out);
            path.pop();
        }
    }

    /// Replace the leaf `target` with `replacement` built from it.
    fn replace_leaf(&mut self, target: W, replacement: &mut dyn FnMut(W) -> Node<W>) -> bool {
        match self {
            Node::Leaf(w) if *w == target => {
                *self = replacement(target);
                true
            }
            Node::Leaf(_) => false,
            Node::Split { children, .. } => children
                .iter_mut()
                .any(|c| c.replace_leaf(target, replacement)),
        }
    }

    /// Remove `w`; returns the remaining node, or `None` if this node was the
    /// leaf itself.
    fn remove(self, w: W) -> Option<Node<W>> {
        match self {
            Node::Leaf(x) if x == w => None,
            leaf @ Node::Leaf(_) => Some(leaf),
            Node::Split {
                axis,
                ratio,
                children,
            } => {
                let [first, second] = *children;
                match (first.remove(w), second.remove(w)) {
                    (Some(a), Some(b)) => Some(Node::Split {
                        axis,
                        ratio,
                        children: Box::new([a, b]),
                    }),
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (None, None) => None,
                }
            }
        }
    }

    fn node_at_mut(&mut self, path: &[bool]) -> Option<&mut Node<W>> {
        match path.split_first() {
            None => Some(self),
            Some((&second, rest)) => match self {
                Node::Split { children, .. } => children[usize::from(second)].node_at_mut(rest),
                Node::Leaf(_) => None,
            },
        }
    }

    fn path_to(&self, w: W, path: &mut NodePath) -> bool {
        match self {
            Node::Leaf(x) => *x == w,
            Node::Split { children, .. } => {
                for (i, child) in children.iter().enumerate() {
                    path.push(i == 1);
                    if child.path_to(w, path) {
                        return true;
                    }
                    path.pop();
                }
                false
            }
        }
    }

    fn swap_leaves(&mut self, a: W, b: W) {
        match self {
            Node::Leaf(w) if *w == a => *w = b,
            Node::Leaf(w) if *w == b => *w = a,
            Node::Leaf(_) => {}
            Node::Split { children, .. } => {
                for c in children.iter_mut() {
                    c.swap_leaves(a, b);
                }
            }
        }
    }
}

/// What the two children of a split need at least.
type Room = [(i32, i32); 2];

fn room<W: WindowHandle>(children: &[Node<W>; 2], gap: i32, least: &Minimums<W>) -> Room {
    [
        children[0].minimum(gap, least),
        children[1].minimum(gap, least),
    ]
}

/// How much of `available` the first child gets: what `ratio` says, as long
/// as both have the room they need. Without enough for both, they share the
/// want.
fn share(available: i32, ratio: f32, first: i32, second: i32) -> i32 {
    let wanted = (available as f32 * ratio).round() as i32;
    if first + second <= available {
        wanted.clamp(first, available - second)
    } else {
        let part = f64::from(first) / f64::from((first + second).max(1));
        (f64::from(available) * part).round() as i32
    }
}

/// Divide `rect` into two children with `gap` between them.
fn split_rect(rect: Rect, axis: Axis, ratio: f32, gap: i32, need: Room) -> (Rect, Rect) {
    match axis {
        Axis::Horizontal => {
            let available = (rect.w - gap).max(0);
            let first = share(available, ratio, need[0].0, need[1].0);
            (
                Rect::new(rect.x, rect.y, first, rect.h),
                Rect::new(rect.x + first + gap, rect.y, available - first, rect.h),
            )
        }
        Axis::Vertical => {
            let available = (rect.h - gap).max(0);
            let first = share(available, ratio, need[0].1, need[1].1);
            (
                Rect::new(rect.x, rect.y, rect.w, first),
                Rect::new(rect.x, rect.y + first + gap, rect.w, available - first),
            )
        }
    }
}

/// A binary tree of tiled windows.
#[derive(Debug, Clone, PartialEq)]
pub struct Tree<W> {
    root: Option<Node<W>>,
    least: Minimums<W>,
}

impl<W> Default for Tree<W> {
    fn default() -> Self {
        Self {
            root: None,
            least: Minimums::new(),
        }
    }
}

impl<W: WindowHandle> Tree<W> {
    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    /// The smallest size a window works with, tiled or not.
    pub fn minimum(&self, w: W) -> (i32, i32) {
        need(&self.least, w)
    }

    /// What the windows need at least from now on.
    pub fn set_minimums(&mut self, least: Minimums<W>) {
        self.least = least;
    }

    pub fn contains(&self, w: W) -> bool {
        self.root.as_ref().is_some_and(|r| r.contains(w))
    }

    /// All windows from left/top to right/bottom.
    pub fn windows(&self) -> Vec<W> {
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            root.collect(&mut out);
        }
        out
    }

    /// Rectangles of all windows inside `area`, with `gap` between them.
    pub fn arrange(&self, area: Rect, gap: i32) -> Vec<(W, Rect)> {
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            root.arrange(area, gap, &self.least, &mut out);
        }
        out
    }

    /// All split gaps inside `area`, outermost first.
    pub fn dividers(&self, area: Rect, gap: i32) -> Vec<Divider> {
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            root.dividers(area, gap, &self.least, &mut Vec::new(), &mut out);
        }
        out
    }

    /// Insert `w` by splitting `target` along its longer side, `w` taking
    /// the second half. Without a (known) target the root is split.
    pub fn insert(&mut self, w: W, target: Option<W>, area: Rect, gap: i32) {
        if self.contains(w) {
            return;
        }
        let rects = self.arrange(area, gap);
        let target = target
            .and_then(|t| rects.iter().find(|(x, _)| *x == t).copied())
            .or_else(|| rects.last().copied());
        let Some((target, rect)) = target else {
            self.root = Some(Node::Leaf(w));
            return;
        };
        let axis = if rect.w >= rect.h {
            Axis::Horizontal
        } else {
            Axis::Vertical
        };
        self.split_leaf(target, w, self.fitting(axis, rect, target, w, gap), true);
    }

    /// `axis`, unless two windows only fit into `rect` the other way.
    fn fitting(&self, axis: Axis, rect: Rect, a: W, b: W, gap: i32) -> Axis {
        let (a, b) = (need(&self.least, a), need(&self.least, b));
        let side_by_side = a.0 + gap + b.0 <= rect.w;
        let stacked = a.1 + gap + b.1 <= rect.h;
        match axis {
            Axis::Horizontal if !side_by_side && stacked => Axis::Vertical,
            Axis::Vertical if !stacked && side_by_side => Axis::Horizontal,
            _ => axis,
        }
    }

    /// Insert `w` next to `target` on the side given by `side`.
    /// Returns `false` if `target` is not in the tree.
    pub fn insert_beside(&mut self, w: W, target: W, side: Direction) -> bool {
        if self.contains(w) || !self.contains(target) {
            return false;
        }
        let second = matches!(side, Direction::Right | Direction::Down);
        self.split_leaf(target, w, Axis::of(side), second)
    }

    fn split_leaf(&mut self, target: W, w: W, axis: Axis, w_second: bool) -> bool {
        let Some(root) = self.root.as_mut() else {
            return false;
        };
        root.replace_leaf(target, &mut |t| {
            let (a, b) = if w_second {
                (Node::Leaf(t), Node::Leaf(w))
            } else {
                (Node::Leaf(w), Node::Leaf(t))
            };
            Node::Split {
                axis,
                ratio: 0.5,
                children: Box::new([a, b]),
            }
        })
    }

    /// Wrap the whole tree into a new split with `w` on the `side` edge.
    pub fn insert_at_edge(&mut self, w: W, side: Direction) {
        if self.contains(w) {
            return;
        }
        let leaf = Node::Leaf(w);
        self.root = Some(match self.root.take() {
            None => leaf,
            Some(old) => {
                let children = if matches!(side, Direction::Left | Direction::Up) {
                    [leaf, old]
                } else {
                    [old, leaf]
                };
                Node::Split {
                    axis: Axis::of(side),
                    ratio: 0.5,
                    children: Box::new(children),
                }
            }
        });
    }

    /// Remove `w`; its sibling takes the space. Returns whether it was there.
    pub fn remove(&mut self, w: W) -> bool {
        if !self.contains(w) {
            return false;
        }
        self.root = self.root.take().and_then(|r| r.remove(w));
        true
    }

    /// Exchange the positions of two windows.
    pub fn swap(&mut self, a: W, b: W) -> bool {
        if a == b || !self.contains(a) || !self.contains(b) {
            return false;
        }
        if let Some(root) = self.root.as_mut() {
            root.swap_leaves(a, b);
        }
        true
    }

    /// Path of the leaf holding `w`.
    pub fn path_of(&self, w: W) -> Option<NodePath> {
        let mut path = Vec::new();
        self.root
            .as_ref()
            .filter(|r| r.path_to(w, &mut path))
            .map(|_| path)
    }

    /// Set the ratio of the split at `path`, clamped to 0.1..=0.9.
    pub fn set_ratio(&mut self, path: &[bool], ratio: f32) -> bool {
        let Some(node) = self.root.as_mut().and_then(|r| r.node_at_mut(path)) else {
            return false;
        };
        match node {
            Node::Split { ratio: r, .. } if ratio.is_finite() => {
                *r = ratio.clamp(MIN_RATIO, MAX_RATIO);
                true
            }
            _ => false,
        }
    }

    /// Ratio of the split at `path`.
    pub fn ratio(&self, path: &[bool]) -> Option<f32> {
        let mut node = self.root.as_ref()?;
        for &second in path {
            match node {
                Node::Split { children, .. } => node = &children[usize::from(second)],
                Node::Leaf(_) => return None,
            }
        }
        match node {
            Node::Split { ratio, .. } => Some(*ratio),
            Node::Leaf(_) => None,
        }
    }

    /// Move the nearest split of matching axis above `w` by `delta` in
    /// direction `dir` (left/up shrink the first child).
    pub fn resize(&mut self, w: W, dir: Direction, delta: f32) -> bool {
        let Some(mut path) = self.path_of(w) else {
            return false;
        };
        let axis = Axis::of(dir);
        let sign = match dir {
            Direction::Left | Direction::Up => -1.0,
            Direction::Right | Direction::Down => 1.0,
        };
        while !path.is_empty() {
            path.pop();
            let Some(Node::Split { axis: a, ratio, .. }) =
                self.root.as_mut().and_then(|r| r.node_at_mut(&path))
            else {
                return false;
            };
            if *a == axis {
                *ratio = (*ratio + sign * delta).clamp(MIN_RATIO, MAX_RATIO);
                return true;
            }
        }
        false
    }

    /// Whether `a` and `b` are the two leaves of the same split along `axis`.
    fn are_siblings(&self, a: W, b: W, axis: Axis) -> bool {
        let (Some(pa), Some(pb)) = (self.path_of(a), self.path_of(b)) else {
            return false;
        };
        if pa.len() != pb.len() || pa.is_empty() || pa[..pa.len() - 1] != pb[..pb.len() - 1] {
            return false;
        }
        let parent = &pa[..pa.len() - 1];
        let mut node = self.root.as_ref();
        for &second in parent {
            node = match node {
                Some(Node::Split { children, .. }) => Some(&children[usize::from(second)]),
                _ => None,
            };
        }
        matches!(node, Some(Node::Split { axis: a, .. }) if *a == axis)
    }

    /// Move `w` one step in `dir`: swap with a sibling in that direction,
    /// otherwise re-insert it next to the neighbouring window, or at the edge
    /// of the whole tree if there is no neighbour.
    pub fn move_dir(&mut self, w: W, dir: Direction, area: Rect, gap: i32) -> bool {
        let rects = self.arrange(area, gap);
        let Some(&(_, from)) = rects.iter().find(|(x, _)| *x == w) else {
            return false;
        };
        if rects.len() < 2 {
            return false;
        }
        match neighbor(from, dir, &rects) {
            Some(n) if self.are_siblings(w, n, Axis::of(dir)) => self.swap(w, n),
            Some(n) => {
                self.remove(w);
                let facing = match dir {
                    Direction::Left => Direction::Right,
                    Direction::Right => Direction::Left,
                    Direction::Up => Direction::Down,
                    Direction::Down => Direction::Up,
                };
                self.insert_beside(w, n, facing)
            }
            None => {
                let before = self.clone();
                self.remove(w);
                self.insert_at_edge(w, dir);
                *self != before
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 0, 1000, 600);
    const GAP: i32 = 4;

    fn rect_of(t: &Tree<u32>, w: u32) -> Rect {
        t.arrange(AREA, GAP)
            .into_iter()
            .find(|(x, _)| *x == w)
            .map(|(_, r)| r)
            .unwrap_or_default()
    }

    #[test]
    fn nobody_gets_less_room_than_needed() {
        let mut t = Tree::default();
        let area = Rect::new(0, 0, 1000, 600);
        t.insert(1, None, area, 10);
        t.insert(2, Some(1), area, 10);
        t.set_minimums(vec![(1, (200, 100)), (2, (600, 100))]);
        // Half each would be too little for the second.
        let widths =
            |t: &Tree<i32>| -> Vec<i32> { t.arrange(area, 10).iter().map(|(_, r)| r.w).collect() };
        assert_eq!(widths(&t), [390, 600]);
        assert!(t.set_ratio(&[], 0.1));
        assert_eq!(widths(&t), [200, 790]);
        // Dividers stand where the windows end.
        assert_eq!(t.dividers(area, 10)[0].rect.x, 200);
        // A third one needs its room inside the split, too.
        t.insert(3, Some(2), area, 10);
        t.set_minimums(vec![(1, (200, 0)), (2, (400, 0)), (3, (300, 0))]);
        assert!(t.arrange(area, 10).iter().all(|(w, r)| match w {
            1 => r.w >= 200,
            2 => r.w >= 400,
            _ => r.w >= 300 || r.h < 600,
        }));
    }

    #[test]
    fn too_little_room_is_shared_by_need() {
        let mut t = Tree::default();
        let area = Rect::new(0, 0, 310, 600);
        t.insert(1, None, Rect::new(0, 0, 1000, 600), 10);
        t.insert(2, Some(1), Rect::new(0, 0, 1000, 600), 10);
        t.set_minimums(vec![(1, (200, 0)), (2, (400, 0))]);
        let widths: Vec<i32> = t.arrange(area, 10).iter().map(|(_, r)| r.w).collect();
        assert_eq!(widths, [100, 200]);
    }

    #[test]
    fn windows_go_below_where_they_do_not_fit_beside() {
        let mut t = Tree::default();
        let area = Rect::new(0, 0, 800, 600);
        t.set_minimums(vec![(1, (500, 200)), (2, (500, 200))]);
        t.insert(1, None, area, 10);
        t.insert(2, Some(1), area, 10);
        assert!(t.arrange(area, 10).iter().all(|(_, r)| r.w == 800));
    }

    #[test]
    fn first_window_fills_area() {
        let mut t = Tree::default();
        t.insert(1, None, AREA, GAP);
        assert_eq!(t.arrange(AREA, GAP), vec![(1, AREA)]);
    }

    #[test]
    fn new_window_splits_longer_side_with_gap() {
        let mut t = Tree::default();
        t.insert(1, None, AREA, GAP);
        t.insert(2, Some(1), AREA, GAP);
        assert_eq!(rect_of(&t, 1), Rect::new(0, 0, 498, 600));
        assert_eq!(rect_of(&t, 2), Rect::new(502, 0, 498, 600));
        // 498x600 is taller than wide: the next split is vertical.
        t.insert(3, Some(2), AREA, GAP);
        assert_eq!(rect_of(&t, 2), Rect::new(502, 0, 498, 298));
        assert_eq!(rect_of(&t, 3), Rect::new(502, 302, 498, 298));
        assert_eq!(t.windows(), vec![1, 2, 3]);
    }

    #[test]
    fn insert_is_idempotent_and_unknown_target_uses_last() {
        let mut t = Tree::default();
        t.insert(1, None, AREA, GAP);
        t.insert(1, None, AREA, GAP);
        assert_eq!(t.windows(), vec![1]);
        t.insert(2, Some(99), AREA, GAP);
        assert_eq!(t.windows(), vec![1, 2]);
    }

    #[test]
    fn remove_gives_space_to_sibling() {
        let mut t = Tree::default();
        t.insert(1, None, AREA, GAP);
        t.insert(2, Some(1), AREA, GAP);
        t.insert(3, Some(2), AREA, GAP);
        assert!(t.remove(2));
        assert_eq!(rect_of(&t, 3), Rect::new(502, 0, 498, 600));
        assert!(!t.remove(2));
        assert!(t.remove(1));
        assert!(t.remove(3));
        assert!(t.is_empty());
    }

    #[test]
    fn swap_exchanges_rects() {
        let mut t = Tree::default();
        for w in 1..=3 {
            t.insert(w, Some(w - 1), AREA, GAP);
        }
        let r1 = rect_of(&t, 1);
        let r3 = rect_of(&t, 3);
        assert!(t.swap(1, 3));
        assert_eq!(rect_of(&t, 3), r1);
        assert_eq!(rect_of(&t, 1), r3);
        assert!(!t.swap(1, 1));
        assert!(!t.swap(1, 42));
    }

    #[test]
    fn ratio_is_clamped_and_resize_finds_matching_axis() {
        let mut t = Tree::default();
        t.insert(1, None, AREA, GAP);
        t.insert(2, Some(1), AREA, GAP);
        t.insert(3, Some(2), AREA, GAP);
        assert!(t.set_ratio(&[], 0.95));
        assert_eq!(t.ratio(&[]), Some(0.9));
        assert!(t.set_ratio(&[], 0.5));
        assert!(!t.set_ratio(&[false], 0.5), "leaf has no ratio");
        assert!(!t.set_ratio(&[], f32::NAN));
        // Window 3 sits in a vertical split inside a horizontal one.
        assert!(t.resize(3, Direction::Left, 0.1));
        assert_eq!(t.ratio(&[]), Some(0.4));
        assert!(t.resize(3, Direction::Up, 0.1));
        assert_eq!(t.ratio(&[true]), Some(0.4));
        assert!(
            !t.resize(1, Direction::Up, 0.1),
            "no vertical split above 1"
        );
    }

    #[test]
    fn dividers_cover_the_gaps() {
        let mut t = Tree::default();
        t.insert(1, None, AREA, GAP);
        t.insert(2, Some(1), AREA, GAP);
        t.insert(3, Some(2), AREA, GAP);
        let d = t.dividers(AREA, GAP);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].path, Vec::<bool>::new());
        assert_eq!(d[0].axis, Axis::Horizontal);
        assert_eq!(d[0].rect, Rect::new(498, 0, 4, 600));
        assert_eq!(d[1].path, vec![true]);
        assert_eq!(d[1].rect, Rect::new(502, 298, 498, 4));
        assert_eq!(d[1].parent, Rect::new(502, 0, 498, 600));
    }

    #[test]
    fn move_swaps_siblings() {
        let mut t = Tree::default();
        t.insert(1, None, AREA, GAP);
        t.insert(2, Some(1), AREA, GAP);
        assert!(t.move_dir(2, Direction::Left, AREA, GAP));
        assert_eq!(t.windows(), vec![2, 1]);
    }

    #[test]
    fn move_into_other_column() {
        // 1 | (2 / 3): moving 3 left puts it between 1 and 2.
        let mut t = Tree::default();
        t.insert(1, None, AREA, GAP);
        t.insert(2, Some(1), AREA, GAP);
        t.insert(3, Some(2), AREA, GAP);
        assert!(t.move_dir(3, Direction::Left, AREA, GAP));
        assert_eq!(t.windows(), vec![1, 3, 2]);
        let r1 = rect_of(&t, 1);
        let r3 = rect_of(&t, 3);
        let r2 = rect_of(&t, 2);
        assert!(r1.right() <= r3.x && r3.right() <= r2.x);
        assert_eq!(r2.h, 600);
    }

    #[test]
    fn move_at_edge_wraps_tree() {
        // 1 | (2 / 3): moving 3 down creates a full width row at the bottom.
        let mut t = Tree::default();
        t.insert(1, None, AREA, GAP);
        t.insert(2, Some(1), AREA, GAP);
        t.insert(3, Some(2), AREA, GAP);
        assert!(t.move_dir(3, Direction::Down, AREA, GAP));
        let r3 = rect_of(&t, 3);
        assert_eq!(r3.w, 1000);
        assert_eq!(r3.bottom(), 600);
        // Already alone at the bottom edge: nothing changes any more.
        assert!(!t.move_dir(3, Direction::Down, AREA, GAP));
    }

    #[test]
    fn insert_beside_and_paths() {
        let mut t = Tree::default();
        t.insert(1, None, AREA, GAP);
        assert!(t.insert_beside(2, 1, Direction::Up));
        assert_eq!(t.windows(), vec![2, 1]);
        assert_eq!(t.path_of(1), Some(vec![true]));
        assert!(!t.insert_beside(3, 99, Direction::Up));
        assert!(!t.insert_beside(2, 1, Direction::Up));
    }
}
