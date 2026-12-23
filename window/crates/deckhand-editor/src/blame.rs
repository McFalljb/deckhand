//! Who changed each line of a text last, as git has it.

/// A commit that lines of the text are from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlameCommit {
    pub hash: String,
    pub author: String,
    /// In seconds since 1970
    pub at: i64,
    pub subject: String,
}

/// Of a whole text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blame {
    pub commits: Vec<BlameCommit>,
    /// By line, its place in `commits`. None: the line is not committed yet.
    pub lines: Vec<Option<usize>>,
}

impl Blame {
    /// The commit the line `row` (from 0) is from.
    pub fn at(&self, row: usize) -> Option<&BlameCommit> {
        self.commits.get((*self.lines.get(row)?)?)
    }
}
