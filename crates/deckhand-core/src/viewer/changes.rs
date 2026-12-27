//! The commands of a Changes tab. Each finds which checkout the tab is of, and hands it on.

use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        desk::{Done, TabReply},
        files::{ChangesCommit, ChangesDiffFile, ChangesDiscard, ChangesList, ChangesListReply, ChangesOpen, ChangesSelect, ChangesStage, ChangesUnstage, CompareWith},
    },
    error::{ErrorCode, Refusal},
    id::{SessionId, TabId},
    policy::Reach,
};

use super::{Viewer, files, navigate};
use crate::{
    engine::{Cx, Handle, Outcome, Step, Warning, on},
    model::place::{Place, Words},
    sessions::{self, Change, Front, Kind, Sessions, Side, Tab, To},
    workspace::{self, Does, Finds, For, InCheckout, IsIn},
};

pub(super) const THING: Is = Is::Thing { started: false, taken_over: false };

fn checkout_of(cx: &Cx<'_>, tab: TabId) -> Result<InCheckout, Refusal> {
    let kind = cx.model[Sessions].tab(tab)?.kind;
    let found = cx.model[Viewer].changes.get(&tab).cloned();
    found.filter(|_| kind == Kind::Changes).ok_or_else(|| Refusal::new(ErrorCode::WrongKind, format!("{tab} doesn't show changes.")))
}
/// Who gets at the folder that the tab was opened for gets at what is changed there.
fn about_tab(cx: &Cx<'_>, tab: TabId) -> Result<Target, Refusal> {
    about(cx, Some(cx.model[Sessions].tab(tab)?.session), &checkout_of(cx, tab)?.folder)
}
/// The same for what only the user does.
fn its_user(cx: &Cx<'_>, tab: TabId) -> Result<Target, Refusal> {
    about_tab(cx, tab).map(|_| Target::ITSELF)
}
/// `session`: the one that it is asked of. What is Atlas's is for the user, and one's own is the nearest there is.
fn about(cx: &Cx<'_>, session: Option<SessionId>, folder: &Place) -> Result<Target, Refusal> {
    let session = session.or_else(|| cx.at().1.filter(|own| workspace::worked_in(cx.model, *own).is_some_and(|its| its.way_to(folder).is_some())));
    let is_atlas = |id| cx.model[Sessions].session(id).is_ok_and(|it| it.is_atlas());
    if !cx.caller.is_user() && session != cx.at().1 && session.is_some_and(is_atlas) {
        return Err(Refusal::new(ErrorCode::UserOnly, "Only the user looks at the changes of Atlas's session."));
    }
    let at = workspace::reach(cx.model, cx.caller, folder, For::List)?.at;
    let is_own = session.is_some() && session == cx.at().1 && at == Reach::SameProject;
    Ok(Target::new(if is_own { Reach::OwnSession } else { at }, THING))
}
/// The session that somebody names, or else their own, and its folder.
fn session_of<'a>(cx: &'a Cx<'_>, named: Option<SessionId>) -> Result<(SessionId, &'a Place), Refusal> {
    let session = named.or(cx.at().1).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "You are in no session, so say which one."))?;
    cx.model[Sessions].session(session)?;
    let folder = workspace::worked_in(cx.model, session).ok_or_else(|| Refusal::new(ErrorCode::NotNow, format!("{session} is in no folder.")))?;
    Ok((session, folder))
}

/// The session that is to have the tab, and the file or folder that it is for.
fn to_open(cx: &Cx<'_>, it: &ChangesOpen) -> Result<(SessionId, Place), Refusal> {
    let (session, folder) = session_of(cx, it.session)?;
    let place = it.path.as_ref().map(|path| cx.place(path, Some(folder))).transpose()?;
    Ok((session, place.unwrap_or_else(|| folder.clone())))
}
impl Handle<Viewer> for ChangesOpen {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let (session, place) = to_open(cx, self)?;
        about(cx, Some(session), &place)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TabReply> {
        let (session, place) = to_open(cx, &self)?;
        let bounds = workspace::bounds(cx.model, cx.caller, &place, For::List)?;
        cx.wait(on::work(Finds(bounds)), Opens { session, editor: None })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Opens {
    session: SessionId,
    editor: Option<TabId>,
}
impl Step for Opens {
    type Came = IsIn;
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<IsIn, Refusal>) -> Outcome<TabReply> {
        let (IsIn { checkout, file }, session) = (came?, self.session);
        if let Some(tab) = self.editor {
            let (_, source) = navigate::page(cx, tab)?;
            if file.is_none() || checkout.top.way_to(&source.file) != file.as_deref() {
                return Err(Refusal::new(ErrorCode::Stale, "The document no longer names the same file."));
            }
        }
        let is_one = |tab: &TabId| cx.model[Sessions].tab(*tab).is_ok_and(|it| it.session == session);
        let open = cx.model[Viewer].changes.iter().find(|(tab, it)| it.top == checkout.top && is_one(tab)).map(|(tab, _)| *tab);
        // (what an agent opens leaves the user where they are)
        let is_shown = cx.caller.is_user() || matches!(cx.caller, Caller::Script {});
        let tab = open.unwrap_or_else(|| cx.new_id());
        if open.is_none() {
            let is_own = workspace::worked_in(cx.model, session).is_some_and(|folder| checkout.top.way_to(folder).is_some());
            let title = if is_own { Words::new("Changes") } else { Words::new(&format!("Changes · {}", checkout.folder.name())) };
            let front = if !is_shown {
                Front::Behind
            } else if self.editor.is_some() {
                Front::Keys
            } else {
                Front::Shown
            };
            let row = Tab { session, title, child: None, kind: Kind::Changes, stays: false, agent: None };
            sessions::change(cx, session, Change::New { tab, row, to: To::Side(Side::Files), front, preview: false })?;
            cx.model[Viewer].changes.insert(tab, checkout.clone());
        } else if is_shown {
            sessions::change(cx, session, Change::Show { tab, keys: self.editor.is_some() })?;
        }
        if self.editor.is_some() && is_shown {
            let side = if cx.model[Sessions].session(session)?.is_atlas() { Side::Main } else { Side::Files };
            sessions::goes_to(cx, session, Some(side));
        }
        workspace::looks_at_changes(cx, &checkout, file);
        Ok(TabReply { tab, session }.into())
    }
}

fn to_list(cx: &Cx<'_>, it: &ChangesList) -> Result<Place, Refusal> {
    let base = session_of(cx, None).map(|(_, folder)| folder.clone());
    if let Some(path) = &it.path { cx.place(path, base.as_ref().ok()) } else { base }
}
impl Handle<Viewer> for ChangesList {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        match self.tab {
            Some(_) if self.path.is_some() => Err(Refusal::new(ErrorCode::BadArguments, "Name a tab or a folder, and not both.")),
            Some(tab) => about_tab(cx, tab),
            None => about(cx, None, &to_list(cx, self)?),
        }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ChangesListReply> {
        if let Some(tab) = self.tab {
            return checkout_of(cx, tab).and_then(|of| workspace::list_changes(cx, of));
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

impl Handle<Viewer> for ChangesDiscard {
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
/// What needs no more than that it is the user's.
macro_rules! users {
    ($($what:ident: |$cx:ident, $of:ident, $it:ident| $does:expr;)*) => {$(
        impl Handle<Viewer> for $what {
            fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
                its_user(cx, self.tab)
            }
            fn run(self, $cx: &mut Cx<'_>) -> Outcome<Done> {
                let ($of, $it) = (&checkout_of($cx, self.tab)?, self);
                $does
            }
        }
    )*};
}
users! {
    ChangesSelect: |cx, of, it| workspace::select_change(cx, of, it.change);
    ChangesStage: |cx, of, it| workspace::stage(cx, of, &it.file, it.hunk.as_ref(), Does::Stage);
    ChangesUnstage: |cx, of, it| workspace::stage(cx, of, &it.file, it.hunk.as_ref(), Does::Unstage);
    ChangesCommit: |cx, of, it| workspace::commit(cx, of, it.message.as_str());
}

/// Head uses the checkout's own selection (including the staged side). The other comparisons belong to the document.
impl Handle<Viewer> for ChangesDiffFile {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        navigate::about(cx, self.tab, deckhand_protocol::view::DocView::Editor)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TabReply> {
        if self.with != CompareWith::Head {
            return files::compare(cx, self.tab, self.with);
        }
        let (session, page) = navigate::page(cx, self.tab)?;
        workspace::reach(cx.model, cx.caller, &page.file, For::List)?;
        let bounds = workspace::bounds(cx.model, cx.caller, &page.file, For::Read)?;
        cx.wait(on::work(Finds(bounds)), Opens { session, editor: Some(self.tab) })
    }
}
