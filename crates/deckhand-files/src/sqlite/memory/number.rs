//! The number of a piece, which says of which reading it is, and of which kind. So a search knows of each piece that has a word whether
//! somebody may see it, and looks nothing up for that: with a common word that is half of its time, or more.

use super::What;

/// Three numbers in one: the reading in the upper bits, then the place in it, and the kind in the last two.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Number {
    pub reading: i64,
    /// 0 is a chat's title.
    pub place: i64,
    pub what: What,
}
const KIND_BITS: u32 = 2;
const BITS: u32 = 20;
impl Number {
    /// So many places a reading has. What is said after them in a chat isn't searched: that is some 500 MB of talk.
    pub const PLACES: i64 = 1 << (BITS - KIND_BITS);
    /// How SQL reads these two out of a number.
    pub const READING: &str = ">> 20";
    pub const WHAT: &str = "& 3";

    pub fn id(self) -> i64 {
        let Self { reading, place, what } = self;
        assert!((0..=i64::MAX >> BITS).contains(&reading), "no such reading");
        assert!((0..Self::PLACES).contains(&place), "this would be a piece of the next reading");
        reading << BITS | place << KIND_BITS | what as i64
    }
    pub fn of(id: i64) -> Self {
        let what = [What::Speech, What::Call, What::Note, What::Skill][(id & 3) as usize];
        Self { reading: id >> BITS, place: id >> KIND_BITS & (Self::PLACES - 1), what }
    }
    /// The first and the last number that a piece of this reading can have.
    pub fn all_of(reading: i64) -> [i64; 2] {
        [Self { reading, place: 0, what: What::Speech }.id(), Self { reading, place: Self::PLACES - 1, what: What::Skill }.id()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_read_as_it_was_made_and_none_is_of_the_next_reading() {
        const KINDS: [What; 4] = [What::Speech, What::Call, What::Note, What::Skill];
        let sql = rusqlite::Connection::open_in_memory().unwrap();
        for reading in [0, 1, 2, 77, (1 << 43) - 2, (1 << 43) - 1] {
            let [first, last] = Number::all_of(reading);
            assert!(reading == 0 || Number::all_of(reading - 1)[1] == first - 1);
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
    #[should_panic(expected = "a piece of the next reading")]
    fn one_too_many_is_refused() {
        let _ = Number { reading: 1, place: Number::PLACES, what: What::Speech }.id();
    }
}
