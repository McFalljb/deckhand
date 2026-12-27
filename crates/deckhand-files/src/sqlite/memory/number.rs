//! The number of a piece, which says of which reading it is, and of which kind. So a search knows of each piece that has a word whether
//! somebody may see it, and looks nothing up for that: with a common word that is half of its time, or more.

use super::What;

/// Three numbers in one: the reading in the upper bits, then the place in it, and the kind in the last three.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Number {
    pub reading: i64,
    /// 0 is a chat's title. An entry's follows from its number: [`Number::of_entry`].
    pub place: i64,
    pub what: What,
}
const KIND_BITS: u32 = 3;
const BITS: u32 = 21;
impl Number {
    /// So many places a reading has. What is said after them in a chat isn't searched: that is some 500 MB of talk.
    pub const PLACES: i64 = 1 << (BITS - KIND_BITS);
    /// How SQL reads these two out of a number.
    pub const READING: &str = ">> 21";
    pub const WHAT: &str = "& 7";
    /// And where the numbers of a reading begin.
    pub const BEGINS: &str = "<< 21";

    pub fn id(self) -> i64 {
        let Self { reading, place, what } = self;
        assert!((0..=i64::MAX >> BITS).contains(&reading), "no such reading");
        assert!((0..Self::PLACES).contains(&place), "this would be a piece of the next reading");
        reading << BITS | place << KIND_BITS | what as i64
    }
    pub fn of(id: i64) -> Self {
        let what = [What::Speech, What::Call, What::Note, What::Skill, What::Entry][(id & 7) as usize];
        Self { reading: id >> BITS, place: id >> KIND_BITS & (Self::PLACES - 1), what }
    }
    /// The first and the last number that a piece of this reading can have.
    pub fn all_of(reading: i64) -> [i64; 2] {
        [Self { reading, place: 0, what: What::Speech }.id(), Self { reading, place: Self::PLACES - 1, what: What::Entry }.id()]
    }
    /// In which part of its timeline an entry is, which is a reading each, and its place there.
    pub fn of_entry(number: u32) -> (u32, i64) {
        let each = Self::PLACES as u32 - 1;
        (number / each, i64::from(number % each) + 1)
    }
    /// The number of the entry that has this place in this part.
    pub fn entry(self, part: u32) -> u32 {
        part * (Self::PLACES as u32 - 1) + self.place as u32 - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_read_as_it_was_made_and_none_is_of_the_next_reading() {
        const KINDS: [What; 5] = [What::Speech, What::Call, What::Note, What::Skill, What::Entry];
        let sql = rusqlite::Connection::open_in_memory().unwrap();
        for reading in [0, 1, 2, 77, (1 << 42) - 2, (1 << 42) - 1] {
            let [first, last] = Number::all_of(reading);
            assert!(reading == 0 || Number::all_of(reading - 1)[1] < first);
            for (place, what) in [0, 1, 1000, Number::PLACES - 1].into_iter().flat_map(|place| KINDS.map(|what| (place, what))) {
                let number = Number { reading, place, what };
                assert_eq!(Number::of(number.id()), number);
                assert!((first..=last).contains(&number.id()));
                let read = format!("SELECT ?1 {}, ?1 {}", Number::READING, Number::WHAT);
                assert_eq!(sql.query_row(&read, [number.id()], |row| Ok((row.get(0)?, row.get(1)?))), Ok((reading, what as i64)));
            }
        }
    }
    #[test]
    fn an_entry_has_one_place() {
        for number in [0, 1, 262_142, 262_143, 262_144, 1_000_000] {
            let (part, place) = Number::of_entry(number);
            assert!((1..Number::PLACES).contains(&place));
            assert_eq!(Number { reading: 7, place, what: What::Entry }.entry(part), number);
        }
    }
    #[test]
    #[should_panic(expected = "a piece of the next reading")]
    fn one_too_many_is_refused() {
        let _ = Number { reading: 1, place: Number::PLACES, what: What::Speech }.id();
    }
}
