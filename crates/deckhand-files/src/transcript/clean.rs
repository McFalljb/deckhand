//! A text whose secrets are gone. All that is kept of a chat is one, so nobody can forget to hide something.

use crate::secrets::{hidden, hidden_with_addresses};
use serde::{Deserialize, Serialize};
use std::{fmt, ops::Deref};

/// Without secrets and mail addresses. Whichever way one is made, they are hidden then: also when it is read from where it was stored.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Default, Debug, Serialize, Deserialize)]
#[serde(from = "String")]
pub struct Clean(String);

impl Clean {
    /// All of a text at once: what is cut off can say that the rest is a secret.
    pub fn of(text: &str) -> Self {
        Self(hidden_with_addresses(text).into_owned())
    }
    /// At most so many bytes of its beginning.
    pub fn cut(mut self, most: usize) -> Self {
        self.0.truncate(self.0[..self.0.floor_char_boundary(most)].trim_end().len());
        self
    }
    /// All of it in parts of at most so many bytes, between words where there are any.
    pub fn in_parts(&self, most: usize) -> impl Iterator<Item = Self> {
        let mut rest = &*self.0;
        std::iter::from_fn(move || {
            let end = rest.floor_char_boundary(most);
            let space = (end < rest.len()).then(|| rest[..end].rfind(char::is_whitespace)).flatten().filter(|at| *at > most / 2);
            let part;
            (part, rest) = rest.split_at(space.unwrap_or(end));
            (!part.is_empty()).then(|| Self(part.to_owned()))
        })
    }
}
impl From<&str> for Clean {
    fn from(text: &str) -> Self {
        Self::of(text)
    }
}
impl From<String> for Clean {
    fn from(text: String) -> Self {
        Self::of(&text)
    }
}
impl Deref for Clean {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}
impl fmt::Display for Clean {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A name that something is found by, such as a chat's id or its folder, as it is written. `None` if there is a secret in it: with a
/// word in its place it would be the name of others, too. (A mail address is none here: some have one for the name of their home folder.)
pub fn key(name: &str) -> Option<String> {
    (hidden(name) == name).then(|| name.to_owned())
}
