//! How panes share their room, beside a tree that is written as one: a split has its two in it. Every tree with up to four panes,
//! in rooms that are too small, just large enough and large.

use deckhand_protocol::{command::desk::PaneStep, message::PaneRoom};

use super::*;

/// A pane by its number, or a split: its number, whether side by side, the first one's share, and its two.
#[derive(Debug, Clone, PartialEq)]
enum Nest {
    Pane(u64),
    Split(u64, bool, u16, Box<Nest>, Box<Nest>),
}
use Nest::*;

const LEAST: (u32, u32) = (240, 140);
/// A letter is 8 by 16 points, and a pane has 16 and 40 beside its terminal.
fn room(width: u32, height: u32) -> PaneRoom {
    PaneRoom { width, height, cell_w: 8., cell_h: 16., around_w: 16., around_h: 40. }
}
fn pane(id: u64) -> PaneId {
    PaneId::here(id)
}

/// Every shape with so many panes, each split either way. The panes are numbered in their order, and so are the splits.
fn shapes(panes: u64) -> Vec<Nest> {
    fn of(first: u64, panes: u64) -> Vec<Nest> {
        if panes == 1 {
            return vec![Pane(first)];
        }
        let cut = |left: u64| {
            let (ones, others) = (of(first, left), of(first + left, panes - left));
            let both = move |one: Nest| others.clone().into_iter().map(move |other| (one.clone(), other));
            // (between the panes `first + left - 1` and the next there is this one split)
            ones.into_iter().flat_map(both).flat_map(move |(one, other)| [true, false].map(|across| Split(first + left - 1, across, 500, one.clone().into(), other.clone().into())))
        };
        (1..panes).flat_map(cut).collect()
    }
    of(1, panes)
}
impl Nest {
    /// The same made by splitting: each time the last pane of the first half, to the right or down.
    fn tree(&self) -> Tree {
        fn grow(nest: &Nest, tree: &mut Tree) {
            if let Split(id, across, share, one, other) = nest {
                let new = other.panes()[0];
                tree.split(pane(one.panes()[0]), if *across { Direction::Right } else { Direction::Down }, pane(new), SplitId::here(*id));
                tree.share(SplitId::here(*id), *share, None);
                grow(one, tree);
                grow(other, tree);
            }
        }
        let mut tree = Tree::one(pane(self.panes()[0]));
        grow(self, &mut tree);
        assert_eq!(tree.check(), Ok(()));
        tree
    }
    fn of(tree: &Tree) -> Self {
        fn next(nodes: &mut impl Iterator<Item = deckhand_protocol::view::PaneNode>) -> Nest {
            use deckhand_protocol::view::PaneNode;
            match nodes.next().unwrap() {
                PaneNode::Pane(leaf) => Pane(leaf.pane.local.get()),
                PaneNode::Split(it) => Split(it.split.local.get(), it.side_by_side, it.per_mille, next(nodes).into(), next(nodes).into()),
            }
        }
        let first = tree.panes().next().unwrap();
        next(&mut tree.told(|_| (vec![], None), first, None).nodes.into_iter())
    }
    fn panes(&self) -> Vec<u64> {
        match self {
            Pane(id) => vec![*id],
            Split(.., one, other) => [one.panes(), other.panes()].concat(),
        }
    }
    fn without(&self, gone: u64) -> Self {
        match self {
            Split(.., one, other) if **one == Pane(gone) => (**other).clone(),
            Split(.., one, other) if **other == Pane(gone) => (**one).clone(),
            Split(id, across, share, one, other) => Split(*id, *across, *share, one.without(gone).into(), other.without(gone).into()),
            Pane(_) => self.clone(),
        }
    }
    /// What is on the other side of the line that goes with this pane, and there the nearest.
    fn beside(&self, of: u64) -> Option<u64> {
        let Split(.., one, other) = self else { return None };
        match () {
            () if **one == Pane(of) => other.panes().first().copied(),
            () if **other == Pane(of) => one.panes().last().copied(),
            () => one.beside(of).filter(|_| one.panes().contains(&of)).or_else(|| other.beside(of)),
        }
    }
    /// How many there are next to each other, or one above the other.
    fn count(&self, along: bool) -> u32 {
        match self {
            Split(_, across, _, one, other) if *across == along => one.count(along) + other.count(along),
            _ => 1,
        }
    }
    /// From the left, from above, how wide and how high each pane is.
    fn places(&self, [x, y, w, h]: [f64; 4]) -> Vec<[f64; 4]> {
        match self {
            Pane(_) => vec![[x, y, w, h]],
            Split(_, true, _, one, other) => [one.places([x, y, w / 2., h]), other.places([x + w / 2., y, w / 2., h])].concat(),
            Split(_, false, _, one, other) => [one.places([x, y, w, h / 2.]), other.places([x, y + h / 2., w, h / 2.])].concat(),
        }
    }
    fn needs(&self, along: bool) -> u32 {
        let least = if along { LEAST.0 } else { LEAST.1 };
        match self {
            Pane(_) => least,
            Split(_, across, _, one, other) if *across == along => one.needs(along) + 1 + other.needs(along),
            Split(.., one, other) => one.needs(along).max(other.needs(along)),
        }
    }
    fn fits(&self, room: (u32, u32)) -> bool {
        self.needs(true) <= room.0 && self.needs(false) <= room.1
    }
}

fn sizes(tree: &Tree, room: &PaneRoom) -> Vec<(u16, u16)> {
    tree.panes().map(|pane| tree.size_of(pane, room).unwrap()).collect()
}
/// (A letter of 1 by 1 and nothing around it: then a size is the pane's own, in points, up to the most that a terminal has.)
fn points(width: u32, height: u32) -> PaneRoom {
    PaneRoom { width, height, cell_w: 1., cell_h: 1., around_w: 0., around_h: 0. }
}

fn every_shape() -> impl Iterator<Item = Nest> {
    (1..=4).flat_map(shapes)
}

#[test]
fn a_tree_is_what_was_split_and_what_is_left_of_it() {
    let (mut shapes, mut gone) = (0, 0);
    for nest in every_shape() {
        let tree = nest.tree();
        assert_eq!(Nest::of(&tree), nest);
        shapes += 1;
        for id in nest.panes() {
            assert_eq!(tree.beside(pane(id)), nest.beside(id).map(pane), "beside {id} in {nest:?}");
            let mut left = tree.clone();
            left.remove(pane(id));
            assert_eq!(Nest::of(&left), nest.without(id), "{nest:?} without {id}");
            gone += 1;
            for (at, across, is_first) in [(Direction::Left, true, true), (Direction::Right, true, false), (Direction::Up, false, true), (Direction::Down, false, false)] {
                let mut more = tree.clone();
                more.split(pane(id), at, pane(9), SplitId::here(9));
                let both = if is_first { [9, id] } else { [id, 9] };
                assert!(format!("{:?}", Nest::of(&more)).contains(&format!("Split(9, {across}, 500, Pane({}), Pane({}))", both[0], both[1])));
                assert_eq!(Nest::of(&more).without(9), nest);
            }
        }
    }
    assert_eq!((shapes, gone), (1 + 2 + 8 + 40, 1 + 4 + 24 + 160));
}

/// The rooms: from less than one pane has to be, over just enough for one, two or three and one point less, to a large one.
const WIDTHS: [u32; 9] = [0, 100, 480, 481, 721, 722, 963, 1001, 1999];
const HEIGHTS: [u32; 9] = [0, 100, 280, 281, 421, 422, 563, 600, 999];

#[test]
fn a_pane_has_its_least_size_wherever_there_is_room_for_it() {
    let (mut fits, mut splits) = (0, [0, 0]);
    for (nest, (width, height)) in every_shape().flat_map(|nest| WIDTHS.iter().zip(HEIGHTS).map(move |(width, height)| (nest.clone(), (*width, height)))) {
        let (tree, room) = (nest.tree(), points(width, height));
        let ids: Vec<u64> = (1..nest.panes().len() as u64).collect();
        // whatever share is asked for, for whichever split
        for (split, share) in ids.iter().flat_map(|split| [0, 50, 100, 333, 500, 900, 1000].map(|share| (*split, share))) {
            let mut tree = tree.clone();
            tree.share(SplitId::here(split), share, Some(&room));
            assert_eq!(tree.check(), Ok(()));
            let mut again = tree.clone();
            again.share(SplitId::here(split), share, Some(&room));
            assert_eq!(again, tree, "the same share twice");
            if nest.fits((width, height)) {
                fits += 1;
                let sizes = sizes(&tree, &room);
                assert!(sizes.iter().all(|(w, h)| u32::from(*w) >= LEAST.0 && u32::from(*h) >= LEAST.1), "{nest:?} in {width} by {height}: {sizes:?}");
            }
        }
        // a pane is split if both halves have their least size and all others still fit beside them, and never else
        for (id, at) in nest.panes().into_iter().flat_map(|id| [Direction::Right, Direction::Up].map(|at| (id, at))) {
            let across = matches!(at, Direction::Right);
            let own = tree.size_of(pane(id), &room).unwrap();
            let mut more = tree.clone();
            more.split(pane(id), at, pane(9), SplitId::here(9));
            let is_large = if across { u32::from(own.0) > 2 * LEAST.0 } else { u32::from(own.1) > 2 * LEAST.1 };
            let has_room = is_large && Nest::of(&more).needs(across) <= if across { width } else { height };
            assert_eq!(tree.has_room(pane(id), at, &room), has_room, "{nest:?}, {id} in {width} by {height}");
            splits[usize::from(has_room)] += 1;
            if has_room {
                let (half, new) = (more.size_of(pane(id), &room).unwrap(), more.size_of(pane(9), &room).unwrap());
                let (half, new, own) = if across { (half.0, new.0, own.0) } else { (half.1, new.1, own.1) };
                assert!(half.abs_diff(new) <= 1 && half + new + 1 == own, "{own} is split into {half} and {new}");
            }
        }
    }
    assert!(fits > 1000 && splits.iter().all(|times| *times > 100), "{fits} {splits:?}");
}

/// v1: "equal panes equal room along each direction, a split across counting as one".
#[test]
fn evened_out_each_has_as_much_as_the_others_in_its_row() {
    fn assert_even(nest: &Nest) {
        let Split(_, across, share, one, other) = nest else { return };
        let (first, both) = (one.count(*across), one.count(*across) + other.count(*across));
        assert!((i64::from(*share) - i64::from(first * 1000 / both)).abs() <= 1, "{nest:?}");
        assert_even(one);
        assert_even(other);
    }
    for nest in every_shape() {
        let mut tree = nest.tree();
        (1..4).for_each(|split| tree.share(SplitId::here(split), 137, None));
        tree.even_out();
        assert_even(&Nest::of(&tree));
        let mut again = tree.clone();
        again.even_out();
        assert_eq!(again, tree);
    }
}

#[test]
fn a_step_goes_to_the_pane_that_is_there() {
    // 1 | 2      1 is as high as both
    //   | 3 | 4
    let nest = Split(1, true, 500, Pane(1).into(), Split(2, false, 300, Pane(2).into(), Split(3, true, 500, Pane(3).into(), Pane(4).into()).into()).into());
    let tree = nest.tree();
    let to = |from, step| tree.step(pane(from), step).map_or(0, |pane| pane.local.get());
    use PaneStep::*;
    for (from, steps) in [(1, [0, 3, 0, 0, 2, 4]), (2, [1, 0, 0, 3, 3, 1]), (3, [1, 4, 2, 0, 4, 2]), (4, [3, 0, 2, 0, 1, 3])] {
        assert_eq!([Left, Right, Up, Down, Next, Previous].map(|step| to(from, step)), steps, "from {from}");
    }
    // `Next` comes by each pane once and is back then, `Previous` undoes it, and from wherever a step leads there is a way back.
    for nest in every_shape() {
        let tree = nest.tree();
        for from in nest.panes().into_iter().map(pane) {
            // (one pane alone has no next one)
            let next = |at: &PaneId| Some(tree.step(*at, Next).unwrap_or(*at));
            let round: Vec<_> = std::iter::successors(Some(from), next).take(nest.panes().len() + 1).collect();
            assert_eq!((round.iter().collect::<BTreeSet<_>>().len(), round.last()), (nest.panes().len(), Some(&from)), "{nest:?}");
            assert!(round.windows(2).all(|two| tree.step(two[1], Previous).unwrap_or(two[1]) == two[0]));
            // It goes to the one that begins where this one ends, at its middle: the first, if there is a line. (Halves are exact.)
            let all = nest.places([0., 0., 1., 1.]);
            let own = all[from.local.get() as usize - 1];
            for (step, axis, is_ahead) in [(Left, 0, false), (Right, 0, true), (Up, 1, false), (Down, 1, true)] {
                let (across, middle) = (1 - axis, own[1 - axis] + own[3 - axis] / 2.);
                let touches = |it: &[f64; 4]| if is_ahead { own[axis] + own[axis + 2] == it[axis] } else { it[axis] + it[axis + 2] == own[axis] };
                let there = all.iter().position(|it| touches(it) && it[across] <= middle && middle <= it[across] + it[across + 2]);
                assert_eq!(tree.step(from, step), there.map(|at| pane(at as u64 + 1)), "{step:?} from {from} in {nest:?}");
            }
        }
    }
}

/// A new terminal is as large as its pane will be, and what a client says is never trusted.
#[test]
fn a_terminal_fits_in_its_pane() {
    let tree = Split(1, true, 500, Pane(1).into(), Pane(2).into()).tree();
    // (1001 points: 500 for each, and the line. Without the 16 beside it 484, and with 8 for a letter 60 of them)
    assert_eq!(sizes(&tree, &room(1001, 600)), [(60, 35), (60, 35)]);
    let one = Tree::one(pane(1));
    assert_eq!(sizes(&one, &room(1001, 600)), [(123, 35)]);
    assert_eq!(one.size_of(pane(2), &room(1001, 600)), None, "it isn't there");
    let odd = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::MIN_POSITIVE, 0., -8.];
    for (cell, around) in odd.iter().flat_map(|cell| odd.map(|around| (*cell, around))) {
        for (width, height) in [(0, 0), (1, u32::MAX), (u32::MAX, 1)] {
            let room = PaneRoom { width, height, cell_w: cell, cell_h: cell, around_w: around, around_h: around };
            for tree in [&one, &tree] {
                let sizes = tree.panes().filter_map(|pane| tree.size_of(pane, &room)).collect::<Vec<_>>();
                assert!(sizes.iter().all(|(columns, rows)| (1..=2000).contains(columns) && (1..=1000).contains(rows)), "{room:?}: {sizes:?}");
                let _ = tree.has_room(pane(1), Direction::Right, &room);
                let mut tree = tree.clone();
                tree.share(SplitId::here(1), 100, Some(&room));
                assert_eq!(tree.check(), Ok(()));
            }
        }
    }
}

#[test]
fn a_large_pane_does_not_make_room_for_a_split_in_a_squeezed_tree() {
    let tree = Split(1, true, 900, Pane(1).into(), Split(2, true, 500, Pane(2).into(), Pane(3).into()).into()).tree();
    let small = points(600, 600);
    assert!(tree.size_of(pane(1), &small).unwrap().0 >= 481);
    assert!(!tree.has_room(pane(1), Direction::Right, &small));
    assert!(tree.has_room(pane(1), Direction::Right, &points(1200, 600)));
}

#[test]
fn a_large_leaf_cannot_split_when_its_neighbours_are_squeezed() {
    let nest = Split(1, true, 50, Split(2, true, 500, Pane(1).into(), Pane(2).into()).into(), Pane(3).into());
    let tree = nest.tree();
    let narrow = points(600, 600);
    assert!(tree.size_of(pane(3), &narrow).unwrap().0 >= 481);
    assert!(!tree.has_room(pane(3), Direction::Right, &narrow));
    assert!(tree.has_room(pane(3), Direction::Right, &points(963, 600)));
}

#[test]
fn the_leftmost_pane_has_nothing_to_its_left_even_in_a_deep_tree() {
    let mut tree = Tree::one(pane(1));
    for n in 1..=9 {
        tree.split(pane(1), Direction::Right, pane(n + 1), SplitId::here(n));
        tree.share(SplitId::here(n), 50, None);
    }
    assert_eq!(tree.check(), Ok(()));
    assert_eq!(tree.step(pane(1), PaneStep::Left), None);
    assert_eq!(tree.step(pane(1), PaneStep::Right), Some(pane(10)));
}

#[test]
fn the_rightmost_pane_steps_to_its_immediate_left_even_when_centres_round() {
    let mut tree = Tree::one(pane(1));
    for n in 1..=18 {
        tree.split(pane(1), Direction::Left, pane(n + 1), SplitId::here(n));
        tree.share(SplitId::here(n), 950, None);
    }
    assert_eq!(tree.check(), Ok(()));
    assert_eq!(tree.step(pane(1), PaneStep::Right), None);
    assert_eq!(tree.step(pane(1), PaneStep::Left), Some(pane(19)));
}
