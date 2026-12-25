//! One side's panes: how they share its room, which is beside which, and how large each is. It knows no session and no tab.
//!
//! **A tree is a list:** each split stands right before what is in it, first the one and then the other. So no node has to say
//! where it belongs, and none can say it wrong. A pane that goes takes its split off the list with it, and all else is
//! right as it stands.

use std::ops::RangeInclusive;

use deckhand_protocol::{
    command::desk::{Direction, PaneStep},
    id::{PaneId, SplitId, TabId},
    message::PaneRoom,
    view::{PaneLayout, PaneLeaf, PaneNode, PaneSplitNode},
};
use serde::{Deserialize, Serialize};

/// What the first of a split's two can have, in thousandths.
pub const SHARES: RangeInclusive<u16> = 50..=950;
/// How wide and how high a pane is at least, in points.
const LEAST: (u32, u32) = (240, 140);
fn least(across: bool) -> u32 {
    if across { LEAST.0 } else { LEAST.1 }
}
/// The line between two.
const BETWEEN: u32 = 1;
/// What a terminal can have at most, as the session holder has it.
const COLUMNS_MAX: u16 = 2000;
const ROWS_MAX: u16 = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Tree(Vec<Node>);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Node {
    Split(Split),
    Pane(Leaf),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Leaf {
    id: PaneId,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Split {
    id: SplitId,
    side_by_side: bool,
    /// The first one's share.
    per_mille: u16,
}

/// In points, from the left and from above.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}
impl Rect {
    fn along(&self, side_by_side: bool) -> u32 {
        if side_by_side { self.w } else { self.h }
    }
    /// The part of it that begins at `from` and is so `long`.
    fn part(self, side_by_side: bool, from: u32, long: u32) -> Self {
        if side_by_side { Self { x: self.x + from, w: long, ..self } } else { Self { y: self.y + from, h: long, ..self } }
    }
}

impl Split {
    /// How much of `all` the first gets. `least`: what the two need. If there isn't room for both, only the share counts.
    fn first(&self, all: u32, least: (u32, u32)) -> u32 {
        let share = ((u64::from(all) * u64::from(self.per_mille) + 500) / 1000) as u32;
        if all >= least.0 + least.1 { share.clamp(least.0, all - least.1) } else { share }
    }
}

impl Tree {
    pub fn one(id: PaneId) -> Self {
        Self(vec![Node::Pane(Leaf { id })])
    }
    /// Its panes in their order: from the left, and from above.
    pub fn panes(&self) -> impl DoubleEndedIterator<Item = PaneId> {
        self.0.iter().filter_map(|node| if let Node::Pane(leaf) = node { Some(leaf.id) } else { None })
    }
    pub fn split_ids(&self) -> impl Iterator<Item = SplitId> {
        self.splits().map(|split| split.id)
    }
    fn splits(&self) -> impl Iterator<Item = &Split> {
        self.0.iter().filter_map(|node| if let Node::Split(split) = node { Some(split) } else { None })
    }
    fn place(&self, id: PaneId) -> Option<usize> {
        self.0.iter().position(|node| matches!(node, Node::Pane(leaf) if leaf.id == id))
    }

    /// Where the two stand that each split has. Nothing, if the list isn't one tree.
    fn halves(&self) -> Option<Vec<Option<(usize, usize)>>> {
        let mut halves = vec![None; self.0.len()];
        // (from the end: whatever is whole and still in nothing, the first of them on top)
        let mut whole = vec![];
        for (at, node) in self.0.iter().enumerate().rev() {
            if let Node::Split(_) = node {
                halves[at] = Some((whole.pop()?, whole.pop()?));
            }
            whole.push(at);
        }
        (whole.len() == 1).then_some(halves)
    }
    /// Each split with where it and its two stand, the outer ones first.
    fn each_split(&self) -> Vec<(usize, Split, usize, usize)> {
        let halves = self.halves().expect("it is a tree: `check`");
        let split = |(at, node): (usize, &Node)| if let (Node::Split(split), Some((one, other))) = (node, halves[at]) { Some((at, split.clone(), one, other)) } else { None };
        self.0.iter().enumerate().filter_map(split).collect()
    }
    /// What there is at each node, worked out from what is inside of it.
    fn worked_out<T: Copy>(&self, pane: impl Fn(PaneId) -> T, split: impl Fn(&Split, T, T) -> T) -> Vec<T> {
        let first = self.panes().next().expect("it is a tree: `check`");
        let mut found: Vec<T> = self.0.iter().map(|node| pane(if let Node::Pane(leaf) = node { leaf.id } else { first })).collect();
        for (at, it, one, other) in self.each_split().into_iter().rev() {
            found[at] = split(&it, found[one], found[other]);
        }
        found
    }

    /// Whether each split has its two, and all is in one.
    pub fn is_whole(&self) -> bool {
        self.halves().is_some()
    }
    /// One tree, in which each share is one that can be. (That nothing is in it twice, `Layout::check` holds, for both sides at once.)
    pub fn check(&self) -> Result<(), &'static str> {
        if !self.is_whole() {
            return Err("a split lacks one of its two, or something is in no split");
        }
        if self.splits().any(|split| !SHARES.contains(&split.per_mille)) { Err("a side has next to nothing") } else { Ok(()) }
    }
    /// The same with shares that can be.
    pub fn with_shares(mut self) -> Self {
        self.splits_mut().for_each(|split| split.per_mille = split.per_mille.clamp(*SHARES.start(), *SHARES.end()));
        self
    }
    pub fn panes_mut(&mut self) -> impl Iterator<Item = &mut PaneId> {
        self.0.iter_mut().filter_map(|node| if let Node::Pane(leaf) = node { Some(&mut leaf.id) } else { None })
    }
    fn splits_mut(&mut self) -> impl Iterator<Item = &mut Split> {
        self.0.iter_mut().filter_map(|node| if let Node::Split(split) = node { Some(split) } else { None })
    }
    pub fn split_ids_mut(&mut self) -> impl Iterator<Item = &mut SplitId> {
        self.splits_mut().map(|split| &mut split.id)
    }
    /// Those splits that are in both share their room as in the other one.
    pub fn shares_as_in(&mut self, other: &Self) {
        for split in self.splits_mut() {
            split.per_mille = other.splits().find(|it| it.id == split.id).map_or(split.per_mille, |it| it.per_mille);
        }
    }

    /// Makes a pane beside this one, which gives it half of its room.
    pub fn split(&mut self, beside: PaneId, at: Direction, new: PaneId, id: SplitId) {
        let place = self.place(beside).expect("its pane was looked up");
        let is_first = matches!(at, Direction::Left | Direction::Up);
        self.0.insert(place, Node::Split(Split { id, side_by_side: matches!(at, Direction::Left | Direction::Right), per_mille: 500 }));
        self.0.insert(place + if is_first { 1 } else { 2 }, Node::Pane(Leaf { id: new }));
    }
    /// The pane goes, and what was beside it gets its room. The last one stays.
    pub fn remove(&mut self, pane: PaneId) {
        let split = |at| self.each_split().into_iter().find(|(_, _, one, other)| [*one, *other].contains(&at)).map(|(split, ..)| (split, at));
        if let Some((split, at)) = self.place(pane).and_then(split) {
            self.0.remove(at);
            self.0.remove(split);
        }
    }
    /// The pane that is next to this one across the line that would go with it.
    pub fn beside(&self, pane: PaneId) -> Option<PaneId> {
        let place = self.place(pane)?;
        let is_first = place > 0 && matches!(self.0[place - 1], Node::Split(_));
        self.step(pane, if is_first { PaneStep::Next } else { PaneStep::Previous })
    }

    /// How wide (`across`) or how high each node is at least. `pane`: what each pane needs.
    fn needs(&self, across: bool, pane: impl Fn(PaneId) -> u32) -> Vec<u32> {
        self.worked_out(pane, |split, one, other| if split.side_by_side == across { one + BETWEEN + other } else { one.max(other) })
    }
    /// Where each node is in this room.
    fn rects(&self, room: &PaneRoom) -> Vec<Rect> {
        let needs = [false, true].map(|across| self.needs(across, |_| least(across)));
        // (a client can say anything, and nobody adds up what is larger than this)
        let mut rects = vec![Rect { x: 0, y: 0, w: room.width.min(1 << 20), h: room.height.min(1 << 20) }; self.0.len()];
        for (at, split, one, other) in self.each_split() {
            let (whole, across) = (rects[at], split.side_by_side);
            let all = whole.along(across).saturating_sub(BETWEEN);
            let first = split.first(all, (needs[usize::from(across)][one], needs[usize::from(across)][other]));
            rects[one] = whole.part(across, 0, first);
            rects[other] = whole.part(across, first + BETWEEN, all - first);
        }
        rects
    }
    fn rect(&self, pane: PaneId, room: &PaneRoom) -> Option<Rect> {
        Some(self.rects(room)[self.place(pane)?])
    }
    /// Whether two panes fit where this one is, and all others beside them. (Panes that are squeezed already leave no room, however
    /// large this one is.)
    pub fn has_room(&self, pane: PaneId, at: Direction, room: &PaneRoom) -> bool {
        let across = matches!(at, Direction::Left | Direction::Right);
        let two = 2 * least(across) + BETWEEN;
        let all = self.needs(across, |id| if id == pane { two } else { least(across) })[0];
        self.rect(pane, room).is_some_and(|rect| rect.along(across) >= two) && self.rects(room)[0].along(across) >= all
    }
    /// How many columns and rows a terminal has in this pane.
    pub fn size_of(&self, pane: PaneId, room: &PaneRoom) -> Option<(u16, u16)> {
        let rect = self.rect(pane, room)?;
        // (a client can say anything. What is no number becomes 0 here, and what is too large the largest)
        let fits = |all: u32, around: f64, cell: f64, most: u16| (cell > 0.).then(|| (((f64::from(all) - around) / cell).floor() as u16).clamp(1, most));
        Some((fits(rect.w, room.around_w, room.cell_w, COLUMNS_MAX)?, fits(rect.h, room.around_h, room.cell_h, ROWS_MAX)?))
    }

    /// Gives the first of the two this share, or as much of it as leaves each pane its least size.
    pub fn share(&mut self, id: SplitId, per_mille: u16, room: Option<&PaneRoom>) {
        let Some((at, split, one, other)) = self.each_split().into_iter().find(|(_, split, ..)| split.id == id) else { return };
        let mut share = per_mille.clamp(*SHARES.start(), *SHARES.end());
        if let Some(room) = room {
            let across = split.side_by_side;
            let needs = self.needs(across, |_| least(across));
            let all = u64::from(self.rects(room)[at].along(across).saturating_sub(BETWEEN));
            let (first, second) = (u64::from(needs[one]), u64::from(needs[other]));
            if all > 0 && first + second <= all {
                let (low, high) = ((first * 1000).div_ceil(all) as u16, ((all - second) * 1000 / all) as u16);
                share = if low <= high { share.clamp(low, high) } else { low };
            }
        }
        if let Node::Split(split) = &mut self.0[at] {
            split.per_mille = share.clamp(*SHARES.start(), *SHARES.end());
        }
    }
    /// As much room for each pane as for the others in its row or column. What is split the other way counts as one.
    pub fn even_out(&mut self) {
        // (across, and down)
        let count = self.worked_out(|_| (1_u32, 1_u32), |split, one, other| if split.side_by_side { (one.0 + other.0, 1) } else { (1, one.1 + other.1) });
        for (at, split, one, other) in self.each_split() {
            let (one, other) = if split.side_by_side { (count[one].0, count[other].0) } else { (count[one].1, count[other].1) };
            let share = (one * 1000 + (one + other) / 2) / (one + other);
            self.0[at] = Node::Split(Split { per_mille: (share as u16).clamp(*SHARES.start(), *SHARES.end()), ..split });
        }
    }

    /// The pane that way. The next one after the last is the first; past an edge there is none.
    pub fn step(&self, from: PaneId, step: PaneStep) -> Option<PaneId> {
        let panes: Vec<_> = self.panes().collect();
        let at = panes.iter().position(|pane| *pane == from)?;
        let to = match step {
            PaneStep::Next => panes[(at + 1) % panes.len()],
            PaneStep::Previous => panes[(at + panes.len() - 1) % panes.len()],
            PaneStep::Left | PaneStep::Right | PaneStep::Up | PaneStep::Down => self.towards(from, step)?,
        };
        (to != from).then_some(to)
    }
    /// The one right behind the next line that way. The tree itself says which that is, however small the panes are: up from this one until
    /// a split has something on that side, and down again along the line. Of several there it is the one beside this pane's middle.
    fn towards(&self, from: PaneId, step: PaneStep) -> Option<PaneId> {
        let (across, is_ahead) = match step {
            PaneStep::Left => (true, false),
            PaneStep::Right => (true, true),
            PaneStep::Up => (false, false),
            PaneStep::Down => (false, true),
            PaneStep::Next | PaneStep::Previous => return None,
        };
        let splits = self.each_split();
        // (how far along the line its middle is, of all that is in the node)
        let (mut at, mut middle) = (self.place(from)?, 0.5);
        let share = |split: &Split| f64::from(split.per_mille) / 1000.;
        at = splits.iter().rev().find_map(|(node, split, one, other)| {
            let is_first = at == *one;
            if !is_first && at != *other {
                return None;
            }
            if split.side_by_side == across && is_first == is_ahead {
                return Some(if is_first { *other } else { *one });
            }
            if split.side_by_side != across {
                middle = if is_first { middle * share(split) } else { share(split) + middle * (1. - share(split)) };
            }
            at = *node;
            None
        })?;
        for (node, split, one, other) in &splits {
            if *node != at {
                continue;
            }
            let is_first = if split.side_by_side == across { is_ahead } else { middle <= share(split) };
            if split.side_by_side != across {
                middle = if is_first { middle / share(split) } else { (middle - share(split)) / (1. - share(split)) };
            }
            at = if is_first { *one } else { *other };
        }
        if let Node::Pane(leaf) = &self.0[at] { Some(leaf.id) } else { None }
    }

    /// As clients are shown it. `tabs`: those of a pane, and which one it shows.
    pub fn told(&self, tabs: impl Fn(PaneId) -> (Vec<TabId>, Option<TabId>), focused: PaneId, zoomed: Option<PaneId>) -> PaneLayout {
        let mut within = vec![None; self.0.len()];
        for (_, split, one, other) in self.each_split() {
            (within[one], within[other]) = (Some(split.id), Some(split.id));
        }
        let node = |(node, within): (&Node, Option<SplitId>)| match node {
            Node::Split(it) => PaneNode::Split(PaneSplitNode { split: it.id, side_by_side: it.side_by_side, per_mille: it.per_mille, within }),
            Node::Pane(leaf) => {
                let (tabs, active) = tabs(leaf.id);
                PaneNode::Pane(PaneLeaf { pane: leaf.id, tabs, within, active })
            }
        };
        PaneLayout { nodes: self.0.iter().zip(within).map(node).collect(), focused, zoomed }
    }

    /// Its splits and panes in their order: whether the one or the other, and which way a split goes.
    #[cfg(test)]
    pub(super) fn shape(&self) -> impl Iterator<Item = Option<bool>> {
        self.0.iter().map(|node| if let Node::Split(split) = node { Some(split.side_by_side) } else { None })
    }
}
