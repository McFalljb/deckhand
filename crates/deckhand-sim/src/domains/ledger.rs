//! Changes of files and their undo (`deckhand_core::ledger`), by several people at once and with all else that goes on. What can break in
//! the middle of one change, `ledger::proofs` shows completely.

use std::{collections::BTreeMap, time::Duration};

use deckhand_core::{engine::testing::What as Left, ledger::Image, probe::a_script};
use deckhand_protocol::{
    command::{
        Command,
        library::{LedgerUndo, UndoChange, UndoWhat},
    },
    error::ErrorCode,
};
use serde_json::{Value, json};

use crate::{
    lane::{Dice, Did, Does, Lane, Step},
    run::{Run, WINDOW},
};

const FILES: [&str; 3] = ["/w/ledger/a", "/w/ledger/b", "/w/ledger/c"];

#[derive(Default)]
pub struct Changes {
    /// What somebody wrote past Deckhand last, and the last change that there was then.
    edits: BTreeMap<&'static str, (u64, String)>,
    /// The requests that wrote a text, which nobody else writes: `t`, and the request's number.
    writes: Vec<usize>,
}
impl Lane for Changes {
    const STEPS: &[Step<Self>] = &[("changes", 14, Self::changes), ("undoes", 6, Self::undoes), ("edits", 2, Self::edits)];
    const SOMETIMES: &[&str] = &["a change was done", "a change was undone", "a change found another one in its place", "a change found somebody else's text", "a change went back"];

    /// The core does these of itself, once somebody wants the change.
    fn claims(&mut self, _: &Run, left: &Left) -> bool {
        matches!(left, Left::Job(job) if ["Prepare(chg_", "Act(chg_", "Back(chg_", "Clear(["].iter().any(|its| job.starts_with(its)))
    }
    fn always(&mut self, run: &mut Run) {
        let rows = rows(run);
        if rows.values().any(|row| !is_under_way(row)) {
            run.reached("a change was done");
        }
        if rows.values().any(|row| row["stands"].get("undone").is_some()) {
            run.reached("a change was undone");
        }
        let refused = |code| run.judge.book.iter().any(|asked| asked.refused() == Some(code));
        let (busy, stale) = (refused(ErrorCode::Busy), refused(ErrorCode::Stale));
        busy.then(|| run.reached("a change found another one in its place"));
        stale.then(|| run.reached("a change found somebody else's text"));
        if run.jobs().iter().any(|(_, job)| job.starts_with("Back(")) {
            run.reached("a change went back");
        }
    }
    /// Each file says what the last change of it left there, or what somebody else wrote since. Nothing is in its middle, and nothing is
    /// kept for nobody.
    fn at_rest(&mut self, run: &mut Run) {
        // (nobody waits for what the core does of itself, or tries again)
        for _ in 0..3 {
            run.later(Duration::from_secs(61));
            run.jobs().into_iter().for_each(|(slot, _)| run.works(slot, true));
        }
        let (rows, files) = (rows(run), run.desk.there.0.borrow().files.clone());
        for (id, row) in &rows {
            let left = row["stands"]["under_way"]["left"].as_array();
            assert!(!is_under_way(row) || left.is_some_and(|left| left.iter().all(|it| it["theirs"] == true)), "chg_{id} is in its middle: {row}");
        }
        // (then it doesn't know what is there: nobody put the files back)
        if run.judge.reached.contains_key("an older store was put back") {
            return;
        }
        assert!(run.rows("ledger_unneeded").is_empty(), "{:?}", run.rows("ledger_unneeded"));
        for n in &self.writes {
            let is = json!(Image::of_text(format!("t{n}").as_bytes()));
            let is_there = rows.values().any(|row| !is_under_way(row) && row["parts"].as_array().unwrap().iter().any(|part| part["whole"]["is"] == is));
            let asked = &run.judge.book[*n];
            match asked.refused() {
                None => assert!(is_there || asked.end.is_none(), "{asked} was done, they say, and no change has it: {rows:?}"),
                Some(ErrorCode::Interrupted) => {}
                Some(code) => assert!(!is_there, "{asked} was refused with {code:?}, and it was done: {rows:?}"),
            }
        }
        for at in FILES {
            let its = |row: &Value| row["parts"].as_array().unwrap().iter().map(|part| &part["whole"]).find(|part| part["at"] == at).map(|part| part["is"].clone());
            let last = rows.iter().rev().filter(|(_, row)| !is_under_way(row)).find_map(|(id, row)| Some((*id, its(row)?)));
            let edited = self.edits.get(at).filter(|(since, _)| last.as_ref().is_none_or(|(id, _)| id <= since));
            let expected = match (edited, last) {
                (Some((_, text)), _) => json!(Image::of_text(text.as_bytes())),
                (None, last) => last.map_or(json!(Image::Nothing), |(_, is)| is),
            };
            let there = files.get(at).map_or(Image::Nothing, |text| Image::of_text(&text));
            assert_eq!(json!(there), expected, "{at} says {:?}: {rows:?}", files.get(at).map(String::from_utf8));
        }
    }
}
impl Changes {
    /// One file or two of them, as they are now: to another text, or away.
    fn changes(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let (who, n) = (run.somebody(dice)?, run.next_request());
        let first = dice.below(3) as usize;
        let parts: Vec<_> = (0..=dice.below(2) as usize)
            .map(|nth| {
                let at = FILES[(first + nth) % 3];
                let was = run.desk.there.0.borrow().files.get(at).map_or("-".into(), |text| String::from_utf8(text).expect("a text"));
                let to = if was != "-" && dice.below(4) == 0 { "-".into() } else { format!("t{n}") };
                format!("{at}:{was}>{to}")
            })
            .collect();
        if parts.iter().any(|part| part.ends_with(&format!(">t{n}"))) {
            self.writes.push(n);
        }
        self.asks(run, who, a_script(&format!("change {}", parts.join(" & "))))
    }
    fn undoes(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let change = dice.one_of(run.rows("changes").into_keys())?;
        let what = UndoWhat::Change(UndoChange { change: serde_json::from_str(&change).expect("a change") });
        run.is_here(WINDOW).then(|| self.asks(run, WINDOW, LedgerUndo { what }))?
    }
    /// What becomes of the files is looked at when all is at rest.
    fn asks(&mut self, run: &mut Run, who: usize, command: impl Into<Command>) -> Did {
        use ErrorCode::*;
        // (which one it begins, nobody can say: another one each time that it is sent again)
        let asked = run.asks(who, command, vec![Does::looks(Left::Job("a change, which `claims` knows".into())).beside()]);
        // (`at_rest` looks whether that is true)
        asked.in_own_words([Busy, Stale, Interrupted, AlreadyDone, Gone, NotFound, DiskFull, NoAccess, QueueFull]);
        asked.because(Timeout);
        Some(())
    }
    fn edits(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let (at, text) = (dice.one_of(FILES)?, format!("theirs{}", dice.below(1000)));
        run.desk.there.0.borrow().files.put(at, text.as_bytes());
        self.edits.insert(at, (rows(run).last_key_value().map_or(0, |(id, _)| *id), text));
        Some(())
    }
}
fn rows(run: &Run) -> BTreeMap<u64, Value> {
    run.rows("changes").into_iter().map(|(key, row)| (number(&key), row)).collect()
}
fn number(key: &str) -> u64 {
    key.trim_matches('"').strip_prefix("chg_").and_then(|id| id.parse().ok()).expect("the number of a change")
}
fn is_under_way(row: &Value) -> bool {
    row["stands"].get("under_way").is_some()
}
