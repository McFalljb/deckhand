//! For the tests here: whoever wants the children, in place of `launch`. It wants each until its tab closes, or its start fails.
//! `live["holder"]` in `Probe` is all that was heard.

use deckhand_holder_wire::{
    ChildKey,
    launch::{Confinement, Launch, Role, Size},
    message::Code,
};

use crate::{
    engine::{Cx, above::StartsPrograms},
    model::{self, Domain, Model, rows::state},
    probe::Probe,
    terminal::{self, Fate, News as T},
};

state! {
    pub struct Wanted {
        children: Kept<ChildKey, ()> = "wanted",
    }
}
#[allow(dead_code, reason = "it tells nothing")]
pub enum News {}
struct Sole;
impl StartsPrograms for Sole {}

pub fn is_wanted(model: &Model, child: ChildKey) -> bool {
    model[Wanted].children.get(&child).is_some()
}
pub fn start(cx: &mut Cx<'_>, size: Size) -> ChildKey {
    let child = cx.new_child();
    let launch = Launch { argv: vec!["/home/ada/bin/pi".into()], env: vec![], cwd: "/w/site".into(), label: String::new(), role: Role::Terminal(size), confinement: Confinement };
    cx.start_child(Sole, child, launch).unwrap();
    cx.model[Wanted].children.insert(child, ());
    child
}
pub fn let_go(cx: &mut Cx<'_>, child: ChildKey) {
    cx.model[Wanted].children.remove(&child);
    terminal::is_let_go(cx, child);
    if cx.model[terminal::Terminals].holder().is_some() {
        cx.release_child(Sole, child);
    }
}
impl Domain for Wanted {
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        let Some(news) = news.of::<T>() else { return };
        cx.model[Probe].adds("holder", &format!("{news:?}"));
        match news {
            T::Attached { children, .. } => {
                children.iter().filter(|it| !is_wanted(cx.model, it.0)).map(|it| it.0).collect::<Vec<_>>().into_iter().for_each(|child| cx.release_child(Sole, child));
                terminal::settled(cx, children, is_wanted);
            }
            T::Started { child, fate: Fate::Failed { .. } } | T::Refused { child, code: Code::NoRoom } => let_go(cx, *child),
            _ => {}
        }
    }
}
