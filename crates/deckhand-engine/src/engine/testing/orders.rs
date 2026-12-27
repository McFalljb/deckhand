//! Every order in which things can come one after the other, for the tests of whoever has many of them.

use std::{collections::BTreeSet, panic::AssertUnwindSafe, sync::Mutex};

/// Where one thing comes after the other, for `search`.
pub trait World {
    type Then: Copy + std::fmt::Debug + Send + Sync;
    fn can(&self, then: Self::Then) -> bool;
    /// `false`: that can't be now, or it was refused.
    fn does(&mut self, then: Self::Then) -> bool;
    /// All that has to be so at every moment. `then` came just before.
    fn holds(&mut self, then: Self::Then);
    /// The disturbance is over, and everything has to come to its end.
    fn comes_to_rest(&mut self);
    /// All that can matter for what comes, with each start by its number.
    fn state(&self) -> String;
    /// What came about, in short.
    fn came(&self) -> &BTreeSet<&'static str>;
}
/// From each state that was found, every step is tried once, `deep` of them one after the other. `first`: what has come already. What
/// came about.
#[allow(clippy::disallowed_methods, clippy::disallowed_macros, reason = "each thread has worlds of its own, with a core in each")]
pub fn search<W: World>(new: impl Fn() -> W + Sync, first: &[W::Then], steps: &[W::Then], deep: usize) -> BTreeSet<&'static str> {
    let found: Mutex<(BTreeSet<String>, BTreeSet<&'static str>)> = Mutex::default();
    // If this order can be and leads to something new, everything has to come to its end from there. And these can be next.
    let after = |then: &Vec<W::Then>| -> Vec<Vec<W::Then>> {
        let mut world = new();
        for it in first.iter().chain(then) {
            if !world.does(*it) {
                assert!(!then.is_empty(), "{it:?} can't be at the beginning");
                found.lock().unwrap().1.extend(world.came());
                return vec![];
            }
            world.holds(*it);
        }
        if !found.lock().unwrap().0.insert(world.state()) {
            return vec![];
        }
        let next = steps.iter().filter(|it| world.can(**it)).map(|it| [&then[..], &[*it]].concat()).collect();
        world.comes_to_rest();
        found.lock().unwrap().1.extend(world.came());
        next
    };
    let after = |then: &Vec<W::Then>| std::panic::catch_unwind(AssertUnwindSafe(|| after(then))).unwrap_or_else(|_| panic!("in this order: {first:?}, {then:?}"));
    let mut orders = vec![vec![]];
    for _ in 0..=deep {
        let each = orders.len().div_ceil(std::thread::available_parallelism().map_or(1, usize::from)).max(1);
        orders = std::thread::scope(|scope| {
            let parts: Vec<_> = orders.chunks(each).map(|part| scope.spawn(move || part.iter().flat_map(after).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|part| part.join().expect("see above")).collect()
        });
    }
    let (states, came) = found.into_inner().unwrap();
    println!("{} states", states.len());
    came
}
/// (A token and an epoch of the store are others each time: here each is its place among all of them.)
pub fn by_place(state: &str) -> String {
    let is_token = |word: &str| [16, 64].contains(&word.len()) && word.bytes().all(|it| it.is_ascii_hexdigit());
    let mut seen: Vec<String> = vec![];
    let mut named = String::new();
    for word in state.split_inclusive(|it: char| !it.is_ascii_alphanumeric()) {
        let (word, end) = word.split_at(word.trim_end_matches(|it: char| !it.is_ascii_alphanumeric()).len());
        if is_token(word) {
            let n = seen.iter().position(|it| it == word).unwrap_or(seen.len());
            if n == seen.len() {
                seen.push(word.into());
            }
            named += &format!("token {n}");
        } else {
            named += word;
        }
        named += end;
    }
    named
}
