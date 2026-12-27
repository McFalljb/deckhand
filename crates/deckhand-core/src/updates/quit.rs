//! Leaving: `quit`, and the window that closes so that a new app takes its place. **Nothing that the user typed is lost unasked,** also if
//! it is only in the window yet, and nobody ends what runs without their yes.
//!
//! | | What runs | The texts |
//! |---|---|---|
//! | `quit` | goes on in the session holder, unless the user has chosen otherwise | are saved, or given up, first |
//! | `quit` with `stop_sessions` | ends | the same |
//! | `update.install` | goes on, and so does this core | the same |
//!
//! Whether something is typed that isn't here, only the window knows. Without a window, or if it doesn't answer, nobody does: then that is
//! what the user is asked about, and it is never taken for *no*. (A job sheet that is open in the window has no way yet to say so.)

use std::time::Duration;

use deckhand_protocol::{
    caller::Caller,
    command::{
        desk::{DocDecision, Done, Quit, UnsavedFate, UpdateInstall},
        files::{DocInTab, DocState, DocStateReply, DocTarget},
    },
    error::{ErrorCode, Refusal},
    id::{DocId, RequestId, TabId},
    view::{ShellState, ShellTab, TabShows},
};

use super::{Updates, exchange, is_ours};
use crate::{
    docs::{self, Docs},
    engine::{Cx, GivenUp, Handle, Outcome, Step, Unasked, Warning, ends, io::ProcessId, on},
    launch,
    model::Model,
    services,
    sessions::{self, Kind, Sessions},
    settings::Settings,
    views::See,
};

/// The window says it at once, or it hangs.
const ANSWERS: Duration = Duration::from_secs(2);
/// So many are named, and the others counted.
const NAMED: usize = 5;

/// What runs, if `all` of it ends, for a question to the user: each program by itself, so that a yes isn't one to another. Without that the
/// session holder keeps it, also one that there is no link to just now.
fn ends_with(cx: &Cx<'_>, all: bool) -> Option<Warning> {
    if !all {
        return None;
    }
    let see = See { model: cx.model, who: &Caller::UserHere {}, client: None };
    let (tabs, sessions) = (sessions::tabs(&see).0, &cx.model[Sessions]);
    let title = |tab: TabId| sessions.tab(tab).map_or_else(|_| tab.to_string(), |tab| tab.title.told().into());
    // (what another machine runs goes on there)
    let is_shell = |tab: TabId| tab.machine.is_none() && sessions.tab(tab).is_ok_and(|tab| tab.kind == Kind::Shell);
    let runs = |shows: &TabShows| matches!(shows, TabShows::Shell(ShellTab { state: ShellState::Running, .. }));
    let shells = tabs.iter().filter(|(tab, row)| is_shell(**tab) && runs(&row.shows)).map(|(tab, _)| (tab.to_string(), title(*tab)));
    let in_tab = |agent| tabs.values().find(|row| matches!(&row.shows, TabShows::Agent(its) if its.agent == agent)).map(|row| row.tab);
    let agents = launch::agents(cx.model).into_iter().map(|(child, agent, _)| {
        let name = agent.map_or_else(|| "a program that Deckhand can't name".into(), |agent| in_tab(agent).map_or_else(|| agent.to_string(), title));
        (child.get().to_string(), name)
    });
    let there: Vec<(String, String)> = shells.chain(agents).collect();
    let named: Vec<_> = there.iter().take(NAMED).map(|(_, name)| &**name).collect();
    let (count, more) = (there.len(), there.len() - named.len());
    let names = match &named[..] {
        [] => return None,
        [one] => (*one).into(),
        _ if more > 0 => format!("{}, and {more} more", named.join(", ")),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    };
    let words = if count == 1 { format!("1 program ends: {names}.") } else { format!("{count} programs end: {names}.") };
    Some(Warning::of(there.iter().map(|(is, _)| is), words))
}
/// Whether the window can say what was typed in it. If not, that is a loss to agree to, of this very window.
fn unknown(cx: &Cx<'_>) -> Option<Warning> {
    let window = cx.model.engine.window();
    let words = match window {
        None => "No window is there that could say whether something in it isn't saved, and what isn't would be lost.",
        Some(link) if cx.model[Updates].silent.get(&link).is_some() => "Deckhand's window doesn't answer, so nobody knows whether something in it isn't saved, and what isn't would be lost.",
        Some(_) => return None,
    };
    Some(Warning::new(&("typed", window.map(|link| link.0)), words))
}
/// What becomes of all that runs when the update is installed.
pub(super) fn effects(_: &Model) -> &'static str {
    "Deckhand's window closes, and the new version opens. What runs goes on."
}

impl Handle<Updates> for Quit {
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let all = stops_all(self) || !cx.model[Settings].keeps_sessions();
        Warning::all(ends_with(cx, all).into_iter().chain(unknown(cx)))
    }
    fn asks(&self, _: &Cx<'_>) -> String {
        if stops_all(self) { "Quit Deckhand and end everything that it runs.".into() } else { "Quit Deckhand.".into() }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let then = if stops_all(&self) { Then::StopAll } else { Then::Quit };
        Leaving { then, unsaved: self.unsaved.unwrap_or_default() }.begin(cx)
    }
}
fn stops_all(it: &Quit) -> bool {
    it.stop_sessions == Some(true)
}
impl Handle<Updates> for UpdateInstall {
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        // (once the apps are exchanged, nothing is lost any more by what is still to come)
        exchange::could(cx).ok().and_then(|_| unknown(cx))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        exchange::could(cx).map_or_else(|_| "Install the update.".into(), |it| format!("Install Deckhand {}, and open it.", super::dotted(it.ready.version)))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        is_ours(cx)?;
        let it = exchange::could(cx)?;
        let then = Then::Install { window: it.window, cdhash: it.ready.cdhash };
        Leaving { then, unsaved: self.unsaved.unwrap_or_default() }.begin(cx)
    }
}

/// What the user has agreed to.
#[derive(Debug, Clone, PartialEq)]
enum Then {
    Quit,
    StopAll,
    /// This app, in the place of the one that this window runs from.
    Install {
        window: ProcessId,
        cdhash: String,
    },
}
#[derive(Debug, Clone, PartialEq)]
struct Leaving {
    then: Then,
    unsaved: Vec<DocDecision>,
}
impl Leaving {
    /// The window first sends what was typed and isn't here yet, from every tab at once.
    fn begin(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let request = cx.request().expect("a command");
        let see = See { model: cx.model, who: &Caller::UserHere {}, client: None };
        let tabs: Vec<_> = sessions::tabs(&see).0.keys().copied().filter(|tab| cx.model[Docs].is_shown_in(*tab)).collect();
        // (whoever has agreed that nobody knows doesn't wait for it once more)
        if tabs.is_empty() || unknown(cx).is_some() {
            return self.go(cx);
        }
        for tab in tabs {
            cx.begin(on::window(tab, DocState { target: DocTarget::Tab(DocInTab { tab }) }), Typed { request, tab })?;
            cx.model[Updates].typed.insert((request, tab), ());
        }
        cx.wait(on::word(ANSWERS), AllTyped { request, leaving: self })
    }
    /// As far as it gets now. It looks at everything anew, so what is typed meanwhile isn't lost.
    fn go(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let all: Vec<_> = cx.model[Docs].unsaved().collect();
        for doc in all {
            let then = docs::decided(cx, doc, &self.unsaved)?;
            let waits = match then {
                UnsavedFate::Save => docs::save(cx, doc).map(|()| true)?,
                // Settle any save now, but only give up the text after a successful exchange.
                UnsavedFate::Discard => docs::discard(cx, doc),
            };
            if waits {
                return cx.wait(on::word(docs::SAVE_WAIT), Saved { leaving: self, doc, then });
            }
        }
        match self.then {
            Then::Quit => {
                if !cx.model[Settings].keeps_sessions() {
                    services::stop_all(cx);
                    if services::is_stopping(cx.model) {
                        return cx.wait(on::word(services::STOP_ALL_WAIT), ServicesStopped { leaving: self });
                    }
                }
                ends::quit(cx, &self.unsaved)?;
            }
            Then::StopAll => {
                services::stop_all(cx);
                if services::is_stopping(cx.model) {
                    return cx.wait(on::word(services::STOP_ALL_WAIT), ServicesStopped { leaving: self });
                }
                ends::stop_all(cx, &self.unsaved)?;
            }
            Then::Install { window, cdhash } => {
                let now = exchange::could(cx)?;
                if now.window != window || now.ready.cdhash != cdhash {
                    return super::refuse(ErrorCode::Stale, "Meanwhile it is another window, or another update, than the one that you agreed to.");
                }
                return exchange::begin(cx);
            }
        }
        Ok(Done {}.into())
    }
}

/// The window has sent what was typed in this tab.
#[derive(Debug, Clone, PartialEq)]
struct Typed {
    request: RequestId,
    tab: TabId,
}
impl Step for Typed {
    type Came = DocStateReply;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<DocStateReply, Refusal>) -> Outcome<Done> {
        if let Some(link) = cx.model.engine.window().filter(|_| came.is_ok()) {
            cx.model[Updates].silent.remove(&link);
        }
        // (a tab that shows no document any more has nothing to say)
        let is_known = came.is_ok() || !cx.model[Docs].is_shown_in(self.tab);
        if is_known && cx.model[Updates].typed.remove(&(self.request, self.tab)).is_some() && !cx.model[Updates].typed.iter().any(|((of, _), _)| *of == self.request) {
            cx.end(&(), |step: &AllTyped| step.request == self.request);
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Typed {}
#[derive(Debug, Clone, PartialEq)]
struct AllTyped {
    request: RequestId,
    leaving: Leaving,
}
impl Step for AllTyped {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came.map_err(|why| {
            if why.code() == ErrorCode::Timeout {
                Refusal::new(ErrorCode::Timeout, "Deckhand's window didn't say whether something in it isn't saved. Try it again to go on without knowing.")
            } else {
                why
            }
        })?;
        self.leaving.go(cx)
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        let of_this: Vec<_> = cx.model[Updates].typed.iter().map(|(key, _)| *key).filter(|(of, _)| *of == self.request).collect();
        of_this.iter().for_each(|key| _ = cx.model[Updates].typed.remove(key));
        // (what the user is asked next time)
        let window = cx.model.engine.window().filter(|_| said.code() == ErrorCode::Timeout && !of_this.is_empty());
        window.into_iter().for_each(|link| _ = cx.model[Updates].silent.insert(link, ()));
    }
}
/// Its text is in its file, or isn't. That matters only if it was to be saved.
#[derive(Debug, Clone, PartialEq)]
struct Saved {
    leaving: Leaving,
    doc: DocId,
    then: UnsavedFate,
}
impl Step for Saved {
    type Came = Result<(), Refusal>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        came?.or_else(|why| if self.then == UnsavedFate::Save { Err(why) } else { Ok(()) })?;
        self.leaving.go(cx)
    }
}
pub(super) fn text_saved(cx: &mut Cx<'_>, doc: DocId, how: Result<(), Refusal>) {
    cx.end(&how, |step: &Saved| step.doc == doc);
}
/// Managed services finished stopping (or hit their hard 12-second budget) during `Quit` / `StopAll`.
#[derive(Debug, Clone, PartialEq)]
struct ServicesStopped {
    leaving: Leaving,
}
impl Step for ServicesStopped {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, _: Result<(), Refusal>) -> Outcome<Done> {
        match self.leaving.then {
            Then::Quit => ends::quit(cx, &self.leaving.unsaved)?,
            Then::StopAll => ends::stop_all(cx, &self.leaving.unsaved)?,
            Then::Install { .. } => unreachable!("install never waits for services"),
        }
        Ok(Done {}.into())
    }
}
pub(super) fn services_stopped(cx: &mut Cx<'_>) {
    cx.end(&(), |_: &ServicesStopped| true);
}
