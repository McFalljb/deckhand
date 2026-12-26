//! What `deckhand-core-serve import-v1 --check` answers, as one JSON value: whether there is something of an earlier Deckhand's
//! in the folders that it was asked about. The window may begin only with a [`Earlier::Nothing`] that [`read_earlier`] read.
//! **All else isn't known:** another answer, none, or a program that failed, such as a core that doesn't have this command.

use crate::{
    json::{self, BadJson},
    limits,
    macros::{args, one_of},
    text::SomeLine,
};

one_of! {
    pub enum Earlier {
        /// Nothing, or the user has said what is to become of it.
        Nothing(OfAnEarlierOne) = "nothing",
        /// What the user is shown before they say yes, one line for each thing that would be stopped. It can be none.
        This(Vec<SomeLine>) = "this",
    }
}
args! {
    pub struct OfAnEarlierOne {}
}

/// All that the program said.
pub fn read_earlier(said: &[u8]) -> Result<Earlier, BadJson> {
    json::read(said, limits::JSON)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_these_two_answers_are_one() {
        let session = SomeLine::new("a session").unwrap();
        for (answer, text) in [(Earlier::Nothing(OfAnEarlierOne {}), r#"{"nothing":{}}"#), (Earlier::This(vec![session]), r#"{"this":["a session"]}"#), (Earlier::This(vec![]), r#"{"this":[]}"#)] {
            assert_eq!(serde_json::to_string(&answer).unwrap(), text);
            assert_eq!(read_earlier(format!("{text}\n").as_bytes()), Ok(answer));
        }
        let bad = r#"
null
true
"nothing"
{}
[{}]
["nothing"]
[{"nothing":{}}]
{"nothing":null}
{"nothing":true}
{"nothing":[]}
{"nothing":{"error":"it can't look"}}
{"nothing":{},"error":"it can't look"}
{"nothing":{},"this":[]}
{"nothing":{},"this":null}
{"nothing":{},"nothing":{}}
{"nothing":{}}{"this":[]}
{"nothing":{}} odd
{"this":null}
{"this":{}}
{"this":"a session"}
{"this":[null]}
{"this":[""]}
{"may_begin":true}"#;
        bad.lines().for_each(|text| assert!(read_earlier(text.as_bytes()).is_err(), "{text}"));
        assert!(read_earlier(b"{\"this\":[\"\xff\"]}").is_err(), "it is no text");
    }
}
