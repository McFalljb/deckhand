//! Whether two texts say nearly the same, so that one is to take the place of the other. It goes by the letters alone: each text is cut
//! into all its runs of three, and what counts is how many of them both have. So it needs no words of any language, and a number or a name
//! that differs doesn't hide that the rest is the same. **It only ever asks back:** whoever means both says so.

use std::collections::BTreeMap;

/// Of a hundred runs that the two have together, so many are in both.
const ALIKE: usize = 62;
/// The same of the shorter one alone, which is then said again in the longer one.
const WITHIN: usize = 88;
/// A shorter text is in many others by chance.
const RUNS_MIN: usize = 12;

/// The runs of one text, that many others are compared with.
pub struct Runs {
    /// How often each is in it.
    all: BTreeMap<[char; 3], usize>,
    count: usize,
}
impl Runs {
    pub fn of(text: &str) -> Self {
        let (mut all, mut count) = (BTreeMap::new(), 0);
        each(text, |run| {
            *all.entry(run).or_default() += 1;
            count += 1;
        });
        Self { all, count }
    }
    pub fn are_close(&self, other: &str) -> bool {
        let (mut left, mut both, mut others) = (BTreeMap::new(), 0, 0);
        each(other, |run| {
            others += 1;
            if let Some(times) = self.all.get(&run) {
                let left = left.entry(run).or_insert(*times);
                both += usize::from(*left > 0);
                *left = left.saturating_sub(1);
            }
        });
        let (all, shorter) = (self.count + others, self.count.min(others));
        2 * both * 100 >= ALIKE * all && shorter > 0 || shorter >= RUNS_MIN && both * 100 >= WITHIN * shorter
    }
}
fn each(text: &str, mut does: impl FnMut([char; 3])) {
    let words = text.split(|letter: char| !letter.is_alphanumeric()).filter(|word| !word.is_empty());
    let mut run = ['\0', '\0', ' '];
    for letter in words.flat_map(|word| word.chars().flat_map(char::to_lowercase).chain([' '])) {
        run = [run[1], run[2], letter];
        if run[0] != '\0' {
            does(run);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bounds stand between these: a change of one that moves an example over has to say why here.
    #[test]
    fn the_same_fact_is_close_and_another_isnt() {
        let same = [
            ("Use pnpm, not npm.", "use PNPM and not npm"),
            ("The tests need Postgres 16: start it with `make db`.", "The tests need Postgres 17: start it with `make db`."),
            ("The API listens on port 8080.", "The API now listens on port 9090."),
            ("Deploys go through the staging branch.", "Deploys go through the staging branch first, and Ada has to agree to each before it goes on to production."),
            ("Run the linter before each commit.", "Before each commit, run the linter."),
            ("Die Tests brauchen Postgres 16.", "Die Tests brauchen jetzt Postgres 17."),
            ("部署前先运行所有测试。", "部署之前先运行所有测试。"),
        ];
        let others = [
            ("Use pnpm, not npm.", "The tests need Postgres 16: start it with `make db`."),
            ("The API listens on port 8080.", "The web page is served from the CDN."),
            ("The tests need Postgres 16.", "The tests for the parser are slow on Windows."),
            ("Ada reviews changes to billing.", "Ben reviews changes to the search index."),
            ("Use tabs.", "The generated files use tabs, and everything else two spaces."),
            ("Migrations are written by hand.", "Release notes are written by the release script."),
            ("", "Use pnpm, not npm."),
            ("!", "?"),
        ];
        let wrong = |all: &[(&'static str, &'static str)], is: bool| {
            all.iter().filter(|(one, other)| Runs::of(one).are_close(other) != is || Runs::of(other).are_close(one) != is).copied().collect::<Vec<_>>()
        };
        assert_eq!((wrong(&same, true), wrong(&others, false)), (vec![], vec![]));
    }
}
