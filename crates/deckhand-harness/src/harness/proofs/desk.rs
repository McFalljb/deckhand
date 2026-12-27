//! A core for the tests here: this domain and those that it uses. In place of those above it somebody owns what a test starts, and hears
//! what became of each text and what rang.

use crate::{
    activity::{self, Activity},
    engine::{
        Cx, Setup,
        testing::{Cast, cast, probe::Probe},
    },
    harness::{
        self, AllAbove, Harness, Harnesses, How,
        scripted::{NAMES, SHARES, SILENT, Script},
    },
    launch::{self, Launches},
    ledger::Ledger,
    model::{self, Domain, Model, rows::state},
    policy::{self, Policy},
    settings::Settings,
    terminal::Terminals,
    workspace::{self, Workspace},
};

const ALL: &[&dyn Harness] = &[&NAMES, &SILENT, &SHARES];
static CAST: Cast = Cast {
    is_on: policy::testing::is_on,
    at_the_end: policy::testing::check_all,
    ..cast!(Settings, Policy, Terminals, Launches, Workspace, Ledger, Activity, Harnesses, Script, Somebody; workspace::AllAbove::new(&[]), activity::AllAbove::new(&[], &[], &[], &[]), AllAbove::new(ALL), harness::InstallTabs(|cx, tab, child| {
        if let Some(child) = child { cx.model[Probe].set(&format!("child.{}", tab.local), &child.get().to_string()); }
        else { harness::installer_closed(cx, tab); }
        Ok(())
    }))
};
deckhand_engine::desk!(CAST);
impl Desk {
    pub fn with(setup: Setup) -> Self {
        Self::of(setup, &CAST)
    }
}

state! {
    /// What it hears is in `Probe`: `live["rang"]` has the kind of each notice, and `live["composed"]` each text by its number, with what
    /// became of it.
    pub struct Somebody {}
}
#[allow(dead_code, reason = "it tells nothing")]
pub enum News {}
impl Domain for Somebody {
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(news) = news.of() {
            launch::testing::launched(cx, news, |_, _| false);
        }
        if let Some(activity::News::Rang { notice, .. }) = news.of() {
            cx.model[Probe].adds("rang", &format!("{:?}", notice.kind));
        }
        if let Some(harness::News::Composed { held, how }) = news.of() {
            cx.model[Probe].adds("composed", &format!("{} {how:?}", held.1));
        }
    }
}
/// What was said of texts for an agent's terminal, each by its number.
pub fn composed(model: &Model) -> Vec<(u64, How)> {
    use How::{Dropped, Taken, Unsure};
    let how = |how: &str| [Taken, Dropped, Unsure].into_iter().find(|it| format!("{it:?}") == how).expect("one of them");
    model[Probe].live("composed").unwrap_or_default().lines().map(|line| line.split_once(' ').map(|(n, is)| (n.parse().unwrap(), how(is))).unwrap()).collect()
}
