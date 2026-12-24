//! The engine's own: commands that are a script (`deckhand_core::probe`), so that everything that can come between two steps
//! is tried before the domains are there.

use deckhand_core::probe::{self, a_script};

use crate::{
    lane::{Dice, Did, Does, Lane, Step},
    run::Run,
};

/// `#` is the number of the request, so whatever leaves or is stored says whose it is.
const SCRIPTS: &[&str] = &["set k# 1", "look l#; set k# 1", "act a#; set k# 1", "set j# 1; act a#; look l#; set k# 1", "do (act a#; look l#); act b#; set k# 1", "save /w/s#.md text; set k# 1"];

#[derive(Default)]
pub struct Scripts;
impl Lane for Scripts {
    const NAME: &str = "scripts";
    const STEPS: &[Step<Self>] = &[("asks", 30, Self::asks), ("gone", 2, Self::gone)];
}
impl Scripts {
    fn asks(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = run.somebody(dice)?;
        let script = dice.one_of(SCRIPTS)?.replace('#', &run.next_request().to_string());
        run.asks(who, a_script(&script), does(&script));
        Some(())
    }
    /// What all of them are about goes, or comes back.
    fn gone(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        let is_gone = run.row("probe", "\"gone\"").is_some();
        run.desk.does(|cx| probe::does(cx, if is_gone { "unset gone" } else { "set gone 1" }));
        Some(())
    }
}
fn does(script: &str) -> Vec<Does> {
    let words = script.split([';', '(', ')']).map(|part| part.trim().split(' ').collect::<Vec<_>>());
    let each = words.filter_map(|words| match words[..] {
        ["act", name] => Some(Does::Leaves(format!("Acts({name:?})"))),
        ["set", key, value] => Some(Does::Row { table: "probe", key: format!("{key:?}"), has: format!("{value:?}") }),
        ["save", at, text] => Some(Does::File { at: at.into(), text: text.into() }),
        _ => None,
    });
    each.collect()
}
