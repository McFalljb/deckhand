//! The engine's own: commands that are a script (`deckhand_core::probe`), so that everything that can come between two steps
//! is tried before the domains are there.

use std::collections::BTreeMap;

use deckhand_core::{
    engine::testing::{Ends, What as Leaves},
    limits::{ASKS_PER_CALLER_MAX, PENDING_PER_CLIENT_MAX},
    probe::{self, a_script},
};
use deckhand_protocol::{
    caller::Caller,
    error::ErrorCode,
    message::{CallWhat, ClientMessage, CopyText, CoreMessage, Event, EventName, EventPlace, EventsSubscribe, Happened, OpenOutside},
    text::{Line, Text},
};
use serde_json::json;

use crate::{
    book::End,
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
    "save /w/#/notes.md text; set k# 1",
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
    /// Of two that asked the user the same: the first, and the one that took its place.
    pairs: Vec<(usize, usize)>,
    /// The last event that somebody heard of, and after how many starts of the core.
    events: BTreeMap<usize, EventPlace>,
    starts: u64,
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
        ("asks_the_same", 3, Self::asks_the_same),
        ("asks_too_much", 1, Self::asks_too_much),
        ("listens", 2, Self::listens),
        ("gone", 2, Self::gone),
        ("is_back", 10, Self::is_back),
        ("loses", 3, Self::loses),
        ("word", 3, Self::word),
    ];
    const SOMETIMES: &[&str] = &[
        "it was done",
        "it was refused",
        "a question took the place of an older one",
        "somebody had too many questions open",
        "a client had too many requests open",
        "somebody heard of what another did",
    ];

    /// Nothing is done to what is gone. Whoever listens hears of each thing once, in its order, and not of what they did.
    fn always(&mut self, run: &mut Run) {
        for (who, message) in &run.heard {
            let CoreMessage::Event(Event { place, what: Happened::Command(it), .. }) = message else { continue };
            let last = self.events.insert(*who, *place);
            assert!(last.is_none_or(|last| last < *place), "{who} hears of {place:?} after {last:?}");
            // (all scripts are one caller, and one that has ended isn't the one that came after it)
            let is_theirs = it.by != Caller::Script {} && Some(&it.by) == run.desk.caller(&run.people[*who].it).as_ref();
            assert!(!is_theirs, "{who} hears of what they did themselves");
        }
        if run.starts != self.starts {
            (self.starts, self.events) = (run.starts, BTreeMap::new());
        }
        if !run.heard.is_empty() {
            run.reached("somebody heard of what another did");
        }
        let taken = |(older, _): &(usize, usize)| run.book[*older].end().and_then(End::code) == Some(ErrorCode::Cancelled);
        if self.pairs.extract_if(.., |pair| taken(pair)).count() > 0 {
            run.reached("a question took the place of an older one");
        }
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
        let who = run.somebody(dice)?;
        self.asks_for(who, dice.one_of(scripts)?, run);
        Some(())
    }
    fn asks_for(&mut self, who: usize, script: &str, run: &mut Run) {
        let n = run.next_request();
        let script = script.replace('#', &n.to_string());
        if script.contains("of q") {
            run.does(|cx| probe::does(cx, &format!("set lost.q{n} npm")));
        }
        if script.contains("begin") {
            run.expects(Does::acts(acts(&format!("g{n}"))));
        }
        let mut asked = run.asks(who, a_script(&script), does(&script));
        if script.contains("wait") {
            asked.because(ErrorCode::Timeout);
        }
        if script.contains("refuse") {
            asked.in_own_words([ErrorCode::NotNow]);
        }
        if script.contains("save") {
            asked.in_own_words([ErrorCode::NoAccess]);
        }
        self.asked.insert(n, script);
    }
    /// Once more, with an id of its own, while the user hasn't answered the first.
    fn asks_the_same(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let older = *dice.one_of(self.asked.keys().filter(|n| run.book[**n].may_ask() && run.is_here(run.book[**n].who)))?;
        let script = self.asked[&older].clone();
        // (if both are done after all, the second finds the rows as they should be)
        let does = does(&script).into_iter().map(Does::with_others).collect();
        self.pairs.push((older, run.next_request()));
        self.asked.insert(run.next_request(), script.clone());
        run.asks(run.book[older].who, a_script(&script), does);
        Some(())
    }
    /// More questions than an agent may have open, or more requests than one client may.
    fn asks_too_much(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = dice.one_of([1, 2].into_iter().filter(|who| run.is_here(*who)))?;
        let (many, script) = dice.one_of([(ASKS_PER_CALLER_MAX, "of q#; act a#"), (PENDING_PER_CLIENT_MAX, "wait w#; look w#z")])?;
        (0..=many).for_each(|_| self.asks_for(who, script, run));
        Some(())
    }
    fn listens(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = run.somebody(dice)?;
        let all = EventsSubscribe { only: Some(vec![EventName::Command]), session: None, project: None, harness: None, since: None };
        run.says(who, &ClientMessage::EventsSubscribe(all));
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
        let (n, script) = dice.one_of(self.asked.iter().filter(|(n, script)| script.contains("of q") && run.book[**n].lives()))?;
        let what = dice.one_of(["set lost.q# vim", "set lost.q# npm", "unset lost.q#"])?.replace('#', &n.to_string());
        // (two can have asked for the same)
        self.asked.iter().filter(|(_, other)| *other == script).for_each(|(n, _)| run.asked(*n).because(ErrorCode::Stale));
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
            ["begin", name] => Does::acts(acts(name)).beside(),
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
