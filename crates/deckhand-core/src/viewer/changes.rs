//! The commands of a Changes tab. Each finds which checkout the tab is of, and hands it on.

use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        desk::{Done, TabReply},
        files::{ChangesCommit, ChangesDiscard, ChangesList, ChangesListReply, ChangesOpen, ChangesSelect, ChangesStage, ChangesUnstage},
    },
    error::{ErrorCode, Refusal},
    id::{SessionId, TabId},
    policy::Reach,
    text::Line,
};

use crate::{
    engine::{Cx, Handle, Outcome, Step, Warning, on},
    model::place::Place,
    sessions::{self, Change, Front, Kind, Side, Tab, To},
    workspace::{self, Does, Finds, For, InCheckout, IsIn},
};

const THING: Is = Is::Thing { started: false, taken_over: false };

fn checkout_of(cx: &Cx<'_>, tab: TabId) -> Result<InCheckout, Refusal> {
    let kind = cx.model.sessions.tab(tab)?.kind;
    let found = cx.model.viewer.changes.get(&tab).cloned();
    found.filter(|_| kind == Kind::Changes).ok_or_else(|| Refusal::new(ErrorCode::WrongKind, format!("{tab} doesn't show changes.")))
}
/// Who gets at the folder that the tab was opened for gets at what is changed there.
fn about_tab(cx: &Cx<'_>, tab: TabId) -> Result<Target, Refusal> {
    about(cx, &checkout_of(cx, tab)?.folder)
}
/// The same for what only the user does.
fn its_user(cx: &Cx<'_>, tab: TabId) -> Result<Target, Refusal> {
    about_tab(cx, tab).map(|_| Target::ITSELF)
}
fn about(cx: &Cx<'_>, folder: &Place) -> Result<Target, Refusal> {
    workspace::reach(cx.model, cx.caller, folder, For::List).map(|it| Target::new(it.at, THING))
}
/// The session that somebody names, or else their own, and its folder.
fn session_of<'a>(cx: &'a Cx<'_>, named: Option<SessionId>) -> Result<(SessionId, &'a Place), Refusal> {
    let session = named.or(cx.at().1).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "You are in no session, so say which one."))?;
    cx.model.sessions.session(session)?;
    let folder = workspace::worked_in(cx.model, session).ok_or_else(|| Refusal::new(ErrorCode::NotNow, format!("{session} is in no folder.")))?;
    Ok((session, folder))
}

/// The session that is to have the tab, and the file or folder that it is for.
fn to_open(cx: &Cx<'_>, it: &ChangesOpen) -> Result<(SessionId, Place), Refusal> {
    let (session, folder) = session_of(cx, it.session)?;
    let place = it.path.as_ref().map(|path| cx.place(path, Some(folder))).transpose()?;
    Ok((session, place.unwrap_or_else(|| folder.clone())))
}
impl Handle for ChangesOpen {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let (session, place) = to_open(cx, self)?;
        let it = about(cx, &place)?;
        Ok(if cx.at().1 == Some(session) && it.at == Reach::SameProject { Target::new(Reach::OwnSession, THING) } else { it })
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TabReply> {
        let (session, place) = to_open(cx, &self)?;
        let bounds = workspace::bounds(cx.model, cx.caller, &place, For::List)?;
        cx.wait(on::work(Finds(bounds)), Opens { session })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Opens {
    session: SessionId,
}
impl Step for Opens {
    type Came = IsIn;
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<IsIn, Refusal>) -> Outcome<TabReply> {
        let (IsIn { checkout, file }, session) = (came?, self.session);
        let is_one = |tab: &TabId| cx.model.sessions.tab(*tab).is_ok_and(|it| it.session == session);
        let open = cx.model.viewer.changes.iter().find(|(tab, it)| it.top == checkout.top && is_one(tab)).map(|(tab, _)| *tab);
        // (what an agent opens leaves the user where they are)
        let is_shown = cx.caller.is_user() || matches!(cx.caller, Caller::Script {});
        let tab = match open {
            Some(tab) => {
                if is_shown {
                    sessions::change(cx, session, Change::Show { tab, keys: false })?;
                }
                tab
            }
            None => {
                let is_own = workspace::worked_in(cx.model, session).is_some_and(|folder| checkout.top.way_to(folder).is_some());
                let title = if is_own { Line::cleaned("Changes") } else { Line::cleaned(&format!("Changes · {}", checkout.top.name())) };
                let (tab, front) = (cx.new_id(), if is_shown { Front::Shown } else { Front::Behind });
                let row = Tab { session, title, child: None, kind: Kind::Changes, stays: false };
                sessions::change(cx, session, Change::New { tab, row, to: To::Side(Side::Files), front, preview: false })?;
                cx.model.viewer.changes.insert(tab, checkout.clone());
                tab
            }
        };
        workspace::looks_at_changes(cx, &checkout, file);
        Ok(TabReply { tab, session }.into())
    }
}

fn to_list(cx: &Cx<'_>, it: &ChangesList) -> Result<Place, Refusal> {
    let base = session_of(cx, None).map(|(_, folder)| folder.clone());
    match &it.path {
        Some(path) => cx.place(path, base.as_ref().ok()),
        None => base,
    }
}
impl Handle for ChangesList {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        match self.tab {
            Some(_) if self.path.is_some() => Err(Refusal::new(ErrorCode::BadArguments, "Name a tab or a folder, and not both.")),
            Some(tab) => about_tab(cx, tab),
            None => about(cx, &to_list(cx, self)?),
        }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ChangesListReply> {
        if let Some(tab) = self.tab {
            let of = checkout_of(cx, tab)?;
            return workspace::list_changes(cx, of);
        }
        let bounds = workspace::bounds(cx.model, cx.caller, &to_list(cx, &self)?, For::List)?;
        cx.wait(on::work(Finds(bounds)), Lists)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Lists;
impl Step for Lists {
    type Came = IsIn;
    type Reply = ChangesListReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<IsIn, Refusal>) -> Outcome<ChangesListReply> {
        workspace::list_changes(cx, came?.checkout)
    }
}

impl Handle for ChangesSelect {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        its_user(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let of = checkout_of(cx, self.tab)?;
        workspace::select_change(cx, &of, self.change)
    }
}
impl Handle for ChangesStage {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        its_user(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let of = checkout_of(cx, self.tab)?;
        workspace::stage(cx, &of, &self.file, self.hunk.as_ref(), Does::Stage)
    }
}
impl Handle for ChangesUnstage {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        its_user(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let of = checkout_of(cx, self.tab)?;
        workspace::stage(cx, &of, &self.file, self.hunk.as_ref(), Does::Unstage)
    }
}
impl Handle for ChangesDiscard {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let target = its_user(cx, self.tab)?;
        workspace::may_discard(cx, &checkout_of(cx, self.tab)?, &self.file, self.trash == Some(true))?;
        Ok(target)
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        workspace::discard_loses(cx, &checkout_of(cx, self.tab).ok()?, &self.file)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let of = checkout_of(cx, self.tab)?;
        workspace::discard(cx, &of, &self.file)
    }
}
impl Handle for ChangesCommit {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        its_user(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let of = checkout_of(cx, self.tab)?;
        workspace::commit(cx, &of, self.message.as_str())
    }
}
