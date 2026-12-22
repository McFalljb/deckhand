//! What the panels look up in the files of this Mac (`look()` of the `deckhand` module): off the
//! window's thread, and never what the core hides (`deckhand_find::Guard`).
//!
//! - `{type: "search", root, text, case, word, regex, include, exclude, ignored}`: text in the project's
//!   files ([`deckhand_find::Query`]). It answers `{files: [{path, rel, count, rest, hits: [{line, column, text, at}]}]}`
//!   as it finds them, no more than [`PORTION`] hits at a time (`rest`: more of the file before), then `{done: true, more}`, or `{error}` for words or globs that are wrong.

use deckhand_core_client::env::Env;
use deckhand_find::{Found, Guard, Places, Query, search};
use deckhand_shell::Finds;
use gpui_kit::App;
use serde_json::{Value, json};

use crate::{TEST_HOOKS, app::user_data_dir};

#[derive(Default)]
pub struct Look {}

/// It is made anew each time: an account may have come since.
fn guard() -> Guard {
    let env = Env::process(TEST_HOOKS);
    Guard::new(&Places {
        home: env.get("HOME"),
        pi: env.get("PI_CODING_AGENT_DIR"),
        claude: env.get("CLAUDE_CONFIG_DIR"),
        codex: env.get("CODEX_HOME"),
        copilot: env.get("COPILOT_HOME"),
        config: env.get("XDG_CONFIG_HOME"),
        data: user_data_dir().unwrap_or_default(),
    })
}

fn say(found: &Finds, what: Value) {
    found.try_send(what.to_string()).ok();
}

impl Look {
    pub fn ask(&self, request: Value, found: Finds, cx: &mut App) {
        match request["type"].as_str() {
            Some("search") => match serde_json::from_value::<Query>(request) {
                Ok(query) => cx.background_executor().spawn(async move { look_for(&query, &found) }).detach(),
                Err(error) => say(&found, json!({ "error": error.to_string() })),
            },
            _ => say(&found, json!({ "error": "there is nothing of that kind to look up" })),
        }
    }
}

/// A panel makes rows of this many and the window draws, before the next: it may pass only so much at once.
const PORTION: usize = 400;

fn portions(files: Vec<Found>) -> Vec<Value> {
    let (mut out, mut own, mut size) = (Vec::new(), Vec::new(), 0);
    for file in files {
        for (i, hits) in file.hits.chunks(PORTION).enumerate() {
            if size + hits.len() > PORTION {
                out.push(json!({ "files": std::mem::take(&mut own) }));
                size = 0;
            }
            size += hits.len();
            own.push(json!({ "path": file.path, "rel": file.rel, "count": file.hits.len(), "rest": i > 0, "hits": hits }));
        }
    }
    out.push(json!({ "files": own }));
    out
}

fn look_for(query: &Query, found: &Finds) {
    let ended = search(query, &guard(), &|| found.is_closed(), &mut |files| portions(files).into_iter().for_each(|some| say(found, some)));
    say(
        found,
        match ended {
            Ok(done) => json!({ "done": true, "more": done.more }),
            Err(why) => json!({ "error": why }),
        },
    );
}

#[cfg(test)]
mod tests {
    use deckhand_find::Hit;

    use super::*;

    #[test]
    fn what_is_found_comes_in_portions() {
        let file = |rel: &str, hits: usize| Found { path: rel.into(), rel: rel.into(), hits: (0..hits).map(|i| Hit { line: i as u64 + 1, column: 1, text: "x".into(), at: [0, 1] }).collect() };
        let told = portions(vec![file("a", 3), file("b", 2 * PORTION + 1), file("c", 1)]);
        let said: Vec<Vec<_>> =
            told.iter().map(|some| some["files"].as_array().unwrap().iter().map(|f| (f["rel"].as_str().unwrap(), f["rest"] == true, f["hits"].as_array().unwrap().len())).collect()).collect();
        assert_eq!(said, [vec![("a", false, 3)], vec![("b", false, PORTION)], vec![("b", true, PORTION)], vec![("b", true, 1), ("c", false, 1)]]);
        assert_eq!(told[3]["files"][0]["count"], 2 * PORTION + 1);
    }
}
