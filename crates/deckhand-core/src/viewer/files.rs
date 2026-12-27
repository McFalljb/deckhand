//! Resolve a name once, before going to disk. The destination is a session, not a pane: the caller can move while we wait.

use std::time::Duration;

use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::{
        desk::{Done, LeftTab, OpenedReply, SessionReply, TabReply, WorkspaceOpen},
        files::{CompareWith, DocFollowLink, DocOpenMarkdown, FileOpen, FileShow, FileShowReply, FileTreeReveal},
    },
    error::{ErrorCode, Refusal},
    id::{SessionId, TabId},
    number::Positive,
    text::{FileArg, FileKind, Heading},
    view::DocView,
};

use super::{
    Page, Viewer,
    navigate::{self, Position, page, target},
};
use crate::{
    docs::{self, Docs},
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Kind as FileKindOnDisk, SignIn},
        },
        on,
    },
    mail,
    model::place::{Place, Words},
    sessions::{self, Change, Closes, Front, Kind, Sessions, Side, Tab, To},
    tables::IN_TABS,
    workspace::{self, Bounds, For, OpenIn},
};

fn outside() -> Refusal {
    Refusal::new(ErrorCode::OutsideProject, "The file must stay inside this project or folder.")
}
fn stale() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The file or its folder changed while it was being opened.")
}
fn bad(why: &str) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, why)
}
fn markdown(file: &Place) -> bool {
    let ext = file.path().extension().and_then(|ext| ext.to_str()).unwrap_or_default();
    ["md", "markdown", "mdown", "mkd"].iter().any(|s| ext.eq_ignore_ascii_case(s))
}
/// Only metadata is needed. The client opens the text by tab id (`doc.open`), which checks it again before reading.
#[derive(Debug, PartialEq)]
struct Look {
    named: Place,
    bounds: Bounds,
    folder_ok: bool,
}
impl Look {
    fn at(cx: &Cx<'_>, file: &Place, folder_ok: bool) -> Result<Self, Refusal> {
        Ok(Self { named: file.clone(), bounds: workspace::bounds(cx.model, cx.caller, file, For::Read)?, folder_ok })
    }
}
impl Work for Look {
    type Made = (Place, bool);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        let found = self.bounds.look(files)?;
        let is = found.is.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "The file or folder is missing."))?;
        let folder = is.kind == FileKindOnDisk::Folder;
        if is.kind != FileKindOnDisk::File && !(self.folder_ok && folder) {
            return Err(Refusal::new(ErrorCode::WrongKind, "Choose a regular file."));
        }
        if found.real.path().iter().any(|part| part.as_encoded_bytes().eq_ignore_ascii_case(b".git")) {
            return Err(Refusal::new(ErrorCode::OutsideProject, "What is in .git is git's own."));
        }
        if [files.class(&self.named), files.class(&found.real), is.sign_in].iter().any(|class| *class != SignIn::No) {
            return Err(Refusal::new(ErrorCode::CredentialsFile, "This may contain private credentials."));
        }
        Ok((found.real, folder))
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Where {
    Session(SessionId),
    Files(OpenIn),
}
impl Where {
    fn session(&self) -> Option<SessionId> {
        match self {
            Self::Session(id) => Some(*id),
            Self::Files(_) => None,
        }
    }
    fn ensure(self, cx: &mut Cx<'_>) -> Result<SessionId, Refusal> {
        match self {
            Self::Session(id) => cx.model[Sessions].session(id).map(|_| id),
            Self::Files(of) => {
                if let Some(project) = of.project {
                    workspace::is_listed(cx.model, project)?;
                    if workspace::folder_of(cx.model, project)? != &of.folder {
                        return Err(stale());
                    }
                }
                Ok(sessions::files_session(cx, of))
            }
        }
    }
}
/// The active session has first claim, even within a nested project. Only a user can make a Files session.
fn destination(cx: &Cx<'_>, session: Option<SessionId>, file: &Place) -> Result<(Where, Place), Refusal> {
    if let Some(id) = session {
        let row = cx.model[Sessions].session(id)?;
        let project = row.works_in().and_then(|it| it.project).and_then(|id| workspace::folder_of(cx.model, id).ok());
        for folder in [workspace::worked_in(cx.model, id), project].into_iter().flatten() {
            for root in [folder, workspace::tree_root(cx.model, cx.caller, folder)] {
                if root.way_to(file).is_some() {
                    return Ok((Where::Session(id), root.clone()));
                }
            }
        }
    }
    if matches!(cx.caller, Caller::UserHere {} | Caller::UserInBrowser { .. })
        && let Some(of) = workspace::project_for(cx.model, cx.caller, file)
    {
        let root = if of.folder.way_to(file).is_some() { &of.folder } else { workspace::tree_root(cx.model, cx.caller, &of.folder) };
        let root = root.clone();
        return Ok((Where::Files(of), root));
    }
    Err(outside())
}

#[derive(Debug, Clone, PartialEq)]
struct Opening {
    to: Where,
    root: Place,
    named: Place,
    /// A reopen must not recreate a tab that somebody has just closed.
    was: Option<TabId>,
    view: DocView,
    position: Position,
    preview: bool,
    behind: bool,
    in_ide: bool,
}
impl Opening {
    fn new(cx: &Cx<'_>, session: Option<SessionId>, path: &FileArg, as_page: Option<bool>) -> Result<Self, Refusal> {
        let id = sessions::meant(cx, session).ok();
        if let Some(id) = id {
            cx.model[Sessions].session(id)?;
        }
        let base = id.and_then(|id| workspace::worked_in(cx.model, id)).or_else(|| workspace::shown_tree(cx.model, cx.caller).map(|(_, root)| root));
        let named = cx.place(path, base)?;
        let (to, root) = destination(cx, id, &named)?;
        if session.is_some() && session != to.session() {
            return Err(outside());
        }
        let page = as_page.unwrap_or_else(|| markdown(&named));
        Ok(Self::at(cx, to, root, named, page))
    }
    fn at(cx: &Cx<'_>, to: Where, root: Place, named: Place, as_page: bool) -> Self {
        let view = if as_page { DocView::Page } else { DocView::Editor };
        let behind = !(cx.caller.is_user() || matches!(cx.caller, Caller::Script {}));
        let in_ide = cx.caller.is_user() && sessions::desk(&cx.see()).is_some_and(|desk| desk.left_tab == LeftTab::Files);
        let was = to.session().and_then(|id| {
            cx.model[Viewer].pages.iter().find_map(|(tab, page)| (page.file == named && page.view == view && cx.model[Sessions].tab(*tab).is_ok_and(|row| row.session == id)).then_some(*tab))
        });
        Self { to, root, named, was, view, position: Position::default(), preview: false, behind, in_ide }
    }
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        target(cx, self.to.session(), &self.named)
    }
    fn open(self, cx: &mut Cx<'_>, real: Place) -> Result<(TabReply, bool), Refusal> {
        if self.was.is_some_and(|tab| cx.model[Viewer].pages.get(&tab).is_none_or(|page| page.file != real)) {
            return Err(stale());
        }
        self.root.way_to(&real).ok_or_else(outside)?;
        target(cx, self.to.session(), &real)?;
        let session = self.to.ensure(cx)?;
        let row = cx.model[Sessions].session(session)?;
        let side = if row.is_atlas() || self.view == DocView::Page && !row.files_only && !self.in_ide { Side::Main } else { Side::Files };
        let page = Page { file: real, view: self.view, compared_with: None, source: false, wrap: None, position: Position::default() };
        let (tab, already) = show(cx, session, side, page, self.preview, self.behind)?;
        if self.position != Position::default() {
            self.position.go(cx, tab);
        }
        Ok((TabReply { session, tab }, already))
    }
}
impl Step for Opening {
    type Came = (Place, bool);
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<TabReply> {
        Ok(self.open(cx, came?.0)?.0.into())
    }
}

fn show(cx: &mut Cx<'_>, session: SessionId, side: Side, page: Page, preview: bool, behind: bool) -> Result<(TabId, bool), Refusal> {
    let layout = cx.model[Sessions].layout(session)?;
    let found = cx.model[Viewer].pages.iter().find(|(tab, it)| layout.member(**tab).is_some() && it.file == page.file && it.view == page.view && it.compared_with == page.compared_with);
    let front = if behind { Front::Behind } else { Front::Keys };
    let to = To::Side(side);
    let (tab, already) = if let Some((&tab, _)) = found {
        let member = layout.member(tab).expect("just found");
        let (keep, was) = (member.preview && !preview, layout.side_of(member.pane));
        if !behind {
            if keep {
                sessions::change(cx, session, Change::Keep(tab))?;
            }
            let change =
                if cx.caller.is_user() && page.view == DocView::Page && side == Side::Files && was == Some(Side::Main) { Change::Move { tab, to, front } } else { Change::Show { tab, keys: true } };
            sessions::change(cx, session, change)?;
        }
        (tab, true)
    } else {
        let tab = cx.new_id();
        let row = Tab { session, title: Words::new(page.file.name()), child: None, kind: Kind::Doc, stays: false, agent: None };
        sessions::change(cx, session, Change::New { tab, row, to, front, preview })?;
        docs::shows(cx, tab, page.file.clone());
        cx.model[Viewer].pages.insert(tab, page);
        if preview {
            replace_preview(cx, session, tab)?;
        }
        (tab, false)
    };
    if !behind {
        let layout = cx.model[Sessions].layout(session)?;
        let actual = layout.pane_of(tab).and_then(|pane| layout.side_of(pane));
        sessions::goes_to(cx, session, actual);
        if cx.caller.is_user() {
            workspace::shows_files(cx, session);
        }
    }
    Ok((tab, already))
}
/// Never drop text still in the window, or a comment. Such a preview becomes a kept tab instead.
fn replace_preview(cx: &mut Cx<'_>, session: SessionId, new: TabId) -> Result<(), Refusal> {
    let layout = cx.model[Sessions].layout(session)?;
    let pane = layout.pane_of(new).expect("just opened");
    let old = layout.strip(pane).find(|tab| *tab != new && layout.member(*tab).is_some_and(|it| it.preview) && cx.model[Viewer].pages.get(tab).is_some());
    let Some(tab) = old else { return Ok(()) };
    let closes = Closes { tabs: vec![tab], session: None, comments: None, after: cx.came_after() };
    let keep = cx.model[Docs].is_shown_in(tab) || IN_TABS.iter().any(|it| !matches!(it.lost(cx, &closes), Ok(None)));
    sessions::change(cx, session, if keep { Change::Keep(tab) } else { Change::Close(closes) })
}

impl Handle<Viewer> for FileOpen {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Opening::new(cx, self.session, &self.path, Some(false))?.about(cx)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TabReply> {
        if self.column.is_some() && self.line.is_none() {
            return Err(bad("A column goes with a line."));
        }
        let mut it = Opening::new(cx, self.session, &self.path, Some(false))?;
        it.position = Position { line: self.line, column: self.column, anchor: None };
        it.behind |= self.background == Some(true);
        it.preview = self.preview == Some(true) && !it.behind && cx.caller.is_user();
        cx.wait(on::work(Look::at(cx, &it.named, false)?), it)
    }
}
impl Handle<Viewer> for FileShow {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Opening::new(cx, self.session, &self.path, None)?.about(cx)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<FileShowReply> {
        let mut it = Opening::new(cx, self.session, &self.path, None)?;
        if self.anchor.is_some() && it.view != DocView::Page {
            return Err(bad("A heading goes with a Markdown file."));
        }
        it.position = Position { line: self.line, column: None, anchor: self.anchor };
        cx.wait(on::work(Look::at(cx, &it.named, false)?), Shows(it, self.press))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Shows(Opening, Option<deckhand_protocol::number::Count>);
impl Step for Shows {
    type Came = (Place, bool);
    type Reply = FileShowReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<FileShowReply> {
        let (TabReply { tab, session }, already_open) = self.0.open(cx, came?.0)?;
        if let Some(press) = self.1 {
            mail::opens(cx, press, tab)?;
        }
        let (_, it) = page(cx, tab)?;
        Ok(FileShowReply { tab, session, path: cx.see().file(&it.file), shown_as: it.shown_as(), already_open }.into())
    }
}
fn markdown_open(cx: &Cx<'_>, cmd: &DocOpenMarkdown) -> Result<Opening, Refusal> {
    if let Some(path) = &cmd.path {
        return Opening::new(cx, cmd.session, path, Some(true));
    }
    if !cx.caller.is_user() {
        return Err(Refusal::new(ErrorCode::UserOnly, "Only the user opens Deckhand's own guide."));
    }
    let guide = cx.model.engine.data().inside("atlas/GUIDE.md").ok_or_else(outside)?;
    let session = sessions::meant(cx, cmd.session)?;
    Ok(Opening::at(cx, Where::Session(session), guide.folder().ok_or_else(outside)?, guide, true))
}
impl Handle<Viewer> for DocOpenMarkdown {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        markdown_open(cx, self)?.about(cx)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TabReply> {
        let mut it = markdown_open(cx, &self)?;
        it.position.anchor = self.anchor;
        cx.wait(on::work(Look::at(cx, &it.named, false)?), it)
    }
}

pub(super) fn compare(cx: &mut Cx<'_>, tab: TabId, with: CompareWith) -> Outcome<TabReply> {
    let (session, original) = page(cx, tab)?;
    let page = Page { file: original.file.clone(), view: DocView::Diff, compared_with: Some(with), source: false, wrap: None, position: Position::default() };
    let behind = !(cx.caller.is_user() || matches!(cx.caller, Caller::Script {}));
    let (tab, _) = show(cx, session, Side::Files, page, false, behind)?;
    Ok(TabReply { tab, session }.into())
}

/// Decode before checking the scheme, separators and folder boundary. A plus in a file name stays a plus.
fn decode(text: &str) -> Result<String, Refusal> {
    let invalid = || bad("This link isn't a valid file name or heading.");
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8).ok_or_else(invalid);
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        out.push(if byte == b'%' { digit(bytes.next().ok_or_else(invalid)?)? * 16 + digit(bytes.next().ok_or_else(invalid)?)? } else { byte });
    }
    String::from_utf8(out).map_err(|_| invalid())
}
fn link(cx: &Cx<'_>, it: &DocFollowLink) -> Result<Opening, Refusal> {
    navigate::about(cx, it.tab, DocView::Page)?;
    let (session, source) = page(cx, it.tab)?;
    let url = it.url.as_str().trim();
    let (name, fragment) = url.split_once('#').unwrap_or((url, ""));
    let name = decode(name)?;
    if name.starts_with(['/', '~']) || name.contains([':', '?', '\\']) || name.chars().any(deckhand_protocol::text::unseen) {
        return Err(bad("Only relative file links and headings open here."));
    }
    let (to, root) = destination(cx, Some(session), &source.file)?;
    if to.session() != Some(session) {
        return Err(stale());
    }
    let named = if name.is_empty() {
        source.file.clone()
    } else {
        let folder = source.file.folder().ok_or_else(outside)?;
        let from = root.way_to(&folder).ok_or_else(outside)?;
        root.inside(&format!("{from}/{name}")).ok_or_else(outside)?
    };
    let as_page = name.is_empty() || markdown(&named);
    let mut open = Opening::at(cx, to, root, named, as_page);
    if !fragment.is_empty() {
        let fragment = decode(fragment)?;
        if let Some(line) = fragment.strip_prefix('L').filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())) {
            open.position.line = Some(line.parse().ok().and_then(Positive::new).ok_or_else(|| bad("Invalid line number."))?);
        } else if as_page {
            open.position.anchor = Some(Heading::new(fragment).map_err(|_| bad("Invalid heading."))?);
        } else {
            return Err(bad("Use a line number for a text file."));
        }
    }
    Ok(open)
}
impl Handle<Viewer> for DocFollowLink {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        link(cx, self)?.about(cx)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<OpenedReply> {
        let open = link(cx, &self)?;
        cx.wait(on::work(Look::at(cx, &open.named, false)?), Follows(open))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Follows(Opening);
impl Step for Follows {
    type Came = (Place, bool);
    type Reply = OpenedReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<OpenedReply> {
        let (opened, _) = self.0.open(cx, came?.0)?;
        Ok(OpenedReply { tab: Some(opened.tab) }.into())
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Reveals {
    root: Place,
    file: Place,
}
fn reveal(cx: &Cx<'_>, it: &FileTreeReveal) -> Result<Reveals, Refusal> {
    let root = workspace::shown_tree(cx.model, cx.caller).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "No folder is shown."))?.1;
    let file = match (&it.path, it.tab) {
        (Some(path), None) => cx.place(path, Some(root))?,
        (None, Some(tab)) => page(cx, tab)?.1.file.clone(),
        _ => return Err(bad("Name either a file or the tab that shows it.")),
    };
    if root.way_to(&file).is_none() {
        return Err(outside());
    }
    workspace::reach(cx.model, cx.caller, &file, For::List)?;
    Ok(Reveals { root: root.clone(), file })
}
impl Handle<Viewer> for FileTreeReveal {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let session = self.tab.map(|tab| page(cx, tab).map(|it| it.0)).transpose()?;
        target(cx, session, &reveal(cx, self)?.file)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let it = reveal(cx, &self)?;
        cx.wait(on::work(Look::at(cx, &it.file, false)?), it)
    }
}
impl Step for Reveals {
    type Came = (Place, bool);
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let file = came?.0;
        if workspace::shown_tree(cx.model, cx.caller).map(|(_, root)| root) != Some(&self.root) {
            return Err(stale());
        }
        if self.root.way_to(&file).is_none() {
            return Err(outside());
        }
        workspace::reach(cx.model, cx.caller, &file, For::List)?;
        workspace::reveal(cx, file)
    }
}

impl Handle<Viewer> for WorkspaceOpen {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<SessionReply> {
        if !matches!(self.path.kind(), FileKind::Whole(_)) {
            return Err(bad("Choose an absolute folder or file path."));
        }
        let file = cx.place(&self.path, None)?;
        let current = sessions::meant(cx, None).ok();
        cx.wait(on::work(Look::at(cx, &file, true)?), Workspace(current))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Workspace(Option<SessionId>);
impl Step for Workspace {
    type Came = (Place, bool);
    type Reply = SessionReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<SessionReply> {
        let (real, folder) = came?;
        let (to, root) = match destination(cx, self.0, &real) {
            Ok(found) => found,
            Err(why) if why.code() == ErrorCode::OutsideProject => {
                let root = if folder { real.clone() } else { real.folder().ok_or_else(outside)? };
                if root.folder().is_none()
                    || cx.model.engine.homes().into_iter().flatten().any(|home| root.way_to(home).is_some())
                    || workspace::account_roots(cx.model).any(|own| own.way_to(&root).is_some() || root.way_to(own).is_some())
                {
                    return Err(outside());
                }
                (Where::Files(OpenIn { folder: root.clone(), project: None, alone: true }), root)
            }
            Err(why) => return Err(why),
        };
        if folder {
            let session = to.ensure(cx)?;
            workspace::shows_files(cx, session);
            sessions::goes_to(cx, session, Some(Side::Files));
            Ok(SessionReply { session, tab: None }.into())
        } else {
            let open = Opening::at(cx, to, root, real.clone(), false);
            let (TabReply { session, tab }, _) = open.open(cx, real)?;
            Ok(SessionReply { session, tab: Some(tab) }.into())
        }
    }
}
