//! Who changed each line of a text last, as git has it.

/// A commit that lines of the text are from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlameCommit {
    pub hash: String,
    pub author: String,
    /// In seconds since 1970
    pub at: i64,
    pub subject: String,
    /// What the file was called in it, from the top of the checkout, as far as git tells.
    pub path: Option<String>,
}

/// Where the editors show it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blames {
    #[default]
    Off,
    /// Behind the line the caret is in.
    Line,
    /// Beside every line.
    All,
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
