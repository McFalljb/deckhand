//! The engine's own: commands that are a script (`deckhand_core::probe`), so that everything that can come between two steps
//! is tried before the domains are there.

use std::collections::BTreeMap;

use deckhand_core::{
    engine::testing::{Ends, What as Leaves},
    probe::{self, a_script},
};
use deckhand_protocol::{
    error::ErrorCode,
    message::{CallWhat, CopyText, OpenOutside},
    text::{Line, Text},
};
use serde_json::json;

use crate::{
    lane::{Dice, Did, Does, Lane, Step},
    run::Run,
};

/// `#` is the number of the request, so whatever leaves or is stored says whose it is.
const SCRIPTS: &[&str] = &[
    "set k# 1",
    "look l#; set k# 1",
    "act a#; set k# 1",
    "set j# 1; act a#; set k# 1",
    "act a#; act b#; set k# 1",
    "act a#; look l#; set k# 1",
    "look l#; act a#; set k# 1",
    "set j# 1; look l#; set k# 1",
    "do (act a#); set k# 1",
    "do (set j# 1); act a#; set k# 1",
    "do (look l#; act a#); look m#; set k# 1",
    "do (act a#; look l#); act b#; set k# 1",
    "of q#; set k# 1",
    "of q#; act a#; set k# 1",
    "do (of q#; act a#); set k# 1",
    "act a#; do (of q#; act b#); set k# 1",
    "save /w/s#.md text; set k# 1",
    "wait w#; look w#z; act a#; set k# 1",
    "act a#; refuse no",
    "act a#; look l#; refuse no",
    "set j# 1; act a#; refuse no",
    "do (set j# 1); refuse no",
    "look l#; set k# 1 or set k# 2",
    "act a#; set k# 1 or set k# 2",
    "set j# 1; begin g#; act a#; set k# 1",
    "do (wait w#; look w#z; act a#); set k# 1",
];
/// Over in the turn that they come in.
const QUICK: &[&str] = &["set k# 1", "do (set j# 1); set k# 1", "do (set j# 1); refuse no"];
/// What only the window can do.
const CALLS: &[&str] = &["open https://o#.example; set k# 1", "do (open https://o#.example); act a#; set k# 1", "copy c#; act a#; set k# 1", "copy c#; set k# 1"];

#[derive(Default)]
pub struct Scripts {
    asked: BTreeMap<usize, String>,
    /// What they are all about isn't there any more: now, and before this step.
    is_gone: (bool, bool),
}
fn acts(name: &str) -> Leaves {
    Leaves::Job(format!("Acts({name:?})"))
}
impl Lane for Scripts {
    const STEPS: &[Step<Self>] = &[
        ("asks", 30, Self::asks),
        ("calls", 10, Self::calls),
        ("breaks_off", 1, Self::breaks_off),
        ("gone", 2, Self::gone),
        ("is_back", 10, Self::is_back),
        ("loses", 3, Self::loses),
        ("word", 3, Self::word),
    ];
    const SOMETIMES: &[&str] = &["it was done", "it was refused"];

    /// Nothing is done to what is gone.
    fn always(&mut self, run: &mut Run) {
        // (a full disk or a kill can have undone it, and an older store has what it had)
        self.is_gone = (run.rows("probe").contains_key("\"gone\""), self.is_gone.0);
        if self.is_gone.0 {
            run.trouble(ErrorCode::NotFound);
        } else {
            run.no_trouble(ErrorCode::NotFound);
        }
        if self.is_gone != (true, true) {
            return;
        }
        for left in &run.just_left {
            let of = self.asked.iter().find(|(n, script)| !script.starts_with("of ") && (*left == acts(&format!("a{n}")) || *left == acts(&format!("b{n}"))));
            assert!(of.is_none(), "{left:?} leaves, and what it is about is gone: {of:?}");
        }
    }
    fn heals(&mut self, run: &mut Run) {
        self.is_back(run, &mut Dice(0));
    }
}
impl Scripts {
    fn asks(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        self.asks_one_of(SCRIPTS, run, dice)
    }
    fn calls(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        self.asks_one_of(CALLS, run, dice)
    }
    /// The core ends somewhere in the turn that does it, and nobody hears more.
    fn breaks_off(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        run.somebody(dice)?;
        run.dies(Ends::Killed, dice.below(8), false);
        self.asks_one_of(QUICK, run, dice)
    }
    fn asks_one_of(&mut self, scripts: &[&str], run: &mut Run, dice: &mut Dice) -> Did {
        let (who, n) = (run.somebody(dice)?, run.next_request());
        let script = dice.one_of(scripts)?.replace('#', &n.to_string());
        if script.contains("of q") {
            run.does(|cx| probe::does(cx, &format!("set lost.q{n} npm")));
        }
        if script.contains("begin") {
            run.expects(Does::acts(acts(&format!("g{n}"))));
        }
        let asked = run.asks(who, a_script(&script), does(&script));
        if script.contains("wait") {
            asked.because(ErrorCode::Timeout);
        }
        if script.contains("refuse") {
            asked.says.push(ErrorCode::NotNow);
        }
        self.asked.insert(n, script);
        Some(())
    }
    /// What all of them are about goes.
    fn gone(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        run.trouble(ErrorCode::NotFound);
        run.does(|cx| probe::does(cx, "set gone 1"));
        Some(())
    }
    fn is_back(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        run.rows("probe").get("\"gone\"")?;
        run.does(|cx| probe::does(cx, "unset gone"));
        Some(())
    }
    /// Something else would be lost by now, or nothing.
    fn loses(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let n = *dice.one_of(self.asked.iter().filter(|(n, script)| script.contains("of q") && run.book[**n].lives()))?.0;
        let what = dice.one_of(["set lost.q# vim", "set lost.q# npm", "unset lost.q#"])?.replace('#', &n.to_string());
        run.book[n].because(ErrorCode::Stale);
        run.does(|cx| probe::does(cx, &what));
        Some(())
    }
    /// What some wait for by a word comes. (With a `z`: `w1` stands in `w12`, too.)
    fn word(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let n = *dice.one_of(self.asked.iter().filter(|(n, script)| script.contains("wait") && run.book[**n].lives()))?.0;
        run.does(|cx| probe::does(cx, &format!("end look w{n}z")));
        Some(())
    }
}
/// What a script does, in its order.
fn does(script: &str) -> Vec<Does> {
    let (mut all, mut loses) = (vec![], None);
    let or = script.contains(" or ");
    for part in script.split([';', '(', ')']) {
        let words: Vec<_> = part.split_whitespace().collect();
        let does = match words[..] {
            ["of", what] => {
                loses = Some(format!("lost.{what}"));
                continue;
            }
            ["act", name] => Does::acts(acts(name)),
            ["look", name] => Does::looks(Leaves::Job(format!("Looks({name:?})"))),
            ["open", url] => Does::acts(Leaves::Call(CallWhat::OpenOutside(OpenOutside { url: Line::new(url).expect("a line") }))),
            ["copy", text] => Does::looks(Leaves::Call(CallWhat::CopyText(CopyText { text: Text::new(text).expect("a text") }))),
            ["save", at, text] => Does::saves(at, text),
            ["set", key, value] => Does::row("probe", &key, json!(value)),
            // (one or the other)
            ["set", key, _, "or", ..] => Does::row("probe", &key, json!(null)).anyway(),
            _ => continue,
        };
        let does = if or && !matches!(does.what, crate::lane::What::Row { .. }) { does.perhaps() } else { does };
        all.push(if let Some(key) = &loses { does.loses("probe", key) } else { does });
    }
    all
}
