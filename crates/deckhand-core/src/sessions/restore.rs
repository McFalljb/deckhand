//! Restore the desk's shape without authorizing a program, resuming a chat or opening a document.
use super::{
    Kind, Layout, Session, Sessions, Shown, Side, Tab, Tree,
    arranged::Arranged,
    history::Chat,
    mark,
    membership::{Member, Tabs},
    repair, shown,
    sidebar::{LISTED_MAX, Listed, PinnedOf},
    titles::Title,
};
use crate::{
    activity::Account,
    engine::Cx,
    harness::{self, Chosen},
    model::{
        Model,
        place::{Place, Words},
    },
    workspace::OpenIn,
};
use deckhand_protocol::{
    command::desk::{Direction, LeftTab},
    error::{ErrorCode, Refusal},
    id::{ConversationId, PaneId, ProjectId, SessionId, TabId},
    text::{HarnessId, Wall},
    view::{AtlasPage, DocView},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A dormant tab has no agent, process, open document or permission to launch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dormant {
    Agent { harness: HarnessId, conversation: Option<ConversationId>, folder: Place, account: Option<Place>, chosen: Box<Chosen>, directory: Option<Place>, fork_from: Option<Place> },
    Shell { folder: Place },
    Document { path: Place, view: DocView },
    Browser { address: Words },
    Atlas { page: AtlasPage },
}
impl Dormant {
    fn kind(&self) -> Kind {
        match self {
            Self::Agent { .. } => Kind::Agent,
            Self::Shell { .. } => Kind::Shell,
            Self::Document { .. } => Kind::Doc,
            Self::Browser { .. } => Kind::Browser,
            Self::Atlas { .. } => Kind::Atlas,
        }
    }
}
pub struct RestoredTab {
    pub title: Words,
    pub content: Dormant,
    pub pane: usize,
    pub side: Side,
    pub shown: bool,
    pub focused: bool,
    pub stays: bool,
}
pub enum Arrangement {
    Pane(usize),
    Split { across: bool, per_mille: u16, halves: Box<[Arrangement; 2]> },
}
pub struct RestoredSession {
    pub atlas: bool,
    pub files_only: bool,
    pub at: Option<OpenIn>,
    pub main: Arrangement,
    pub files: Option<Arrangement>,
    pub tabs: Vec<RestoredTab>,
}
fn invalid() -> Refusal {
    Refusal::new(ErrorCode::BadArguments, "Invalid dormant session layout.")
}
fn layout(cx: &mut Cx<'_>, arrangement: &Arrangement) -> Result<(Tree, BTreeMap<usize, PaneId>), Refusal> {
    fn branch(cx: &mut Cx<'_>, tree: &mut Tree, names: &mut BTreeMap<usize, PaneId>, pane: PaneId, part: &Arrangement, depth: usize) -> Result<(), Refusal> {
        if depth > 8 {
            return Err(invalid());
        }
        match part {
            Arrangement::Pane(n) => {
                if names.insert(*n, pane).is_some() {
                    return Err(invalid());
                }
            }
            Arrangement::Split { across, per_mille, halves } => {
                let next = cx.new_id();
                let split = cx.new_id();
                tree.split(pane, if *across { Direction::Right } else { Direction::Down }, next, split);
                tree.share(split, *per_mille, None);
                branch(cx, tree, names, pane, &halves[0], depth + 1)?;
                branch(cx, tree, names, next, &halves[1], depth + 1)?;
            }
        }
        Ok(())
    }
    let first = cx.new_id();
    let mut tree = Tree::one(first);
    let mut names = BTreeMap::new();
    branch(cx, &mut tree, &mut names, first, arrangement, 0)?;
    tree.check().map_err(|_| invalid())?;
    Ok((tree, names))
}
pub fn brings_session(cx: &mut Cx<'_>, input: RestoredSession) -> Result<SessionId, Refusal> {
    if input.files_only && (input.atlas || input.at.is_none()) || input.atlas && super::atlas_session(cx.model).is_some() {
        return Err(invalid());
    }
    for saved in &input.tabs {
        if let Dormant::Agent { harness, chosen, .. } = &saved.content
            && harness::for_history(cx.model, harness, chosen).as_ref() != Some(chosen.as_ref())
        {
            return Err(invalid());
        }
    }
    let id = cx.new_id();
    let (main, main_ids) = layout(cx, &input.main)?;
    let (files, file_ids) = input.files.as_ref().map(|f| layout(cx, f)).transpose()?.unzip();
    let mut row =
        Session { atlas: input.atlas, files_only: input.files_only, unkept: input.files_only, created: None, works_in: input.at, layout: Layout { main, files, tabs: vec![] }, shown: vec![] };
    let mut known = Tabs { atlas: input.atlas, files_only: input.files_only, ..Tabs::default() };
    let mut tabs = vec![];
    let mut focus = None;
    for saved in input.tabs {
        let pane = match saved.side {
            Side::Main => main_ids.get(&saved.pane),
            Side::Files => file_ids.as_ref().and_then(|ids| ids.get(&saved.pane)),
        }
        .copied()
        .ok_or_else(invalid)?;
        let tab = cx.new_id();
        let item = Tab { session: id, title: saved.title, child: None, kind: saved.content.kind(), stays: saved.stays, agent: None };
        known.known.insert(tab, item.what());
        if !known.can_be_on(tab, saved.side) {
            return Err(invalid());
        }
        row.layout.tabs.push(Member { tab, pane, preview: false });
        if saved.shown {
            row.shown.push(Shown { pane, tab: Some(tab) });
        }
        if saved.focused {
            focus = Some(Shown { pane, tab: Some(tab) });
        }
        tabs.push((tab, item, saved.content));
    }
    row.shown.extend(focus);
    let row = repair::All::default().mended(&row, &known, cx);
    row.layout.check(&known).map_err(|_| invalid())?;
    let table = &mut cx.model[Sessions];
    table.sessions.insert(id, row);
    for (tab, item, content) in tabs {
        table.tabs.insert(tab, item);
        table.dormant.insert(tab, content);
    }
    Ok(id)
}
#[derive(Debug, Clone, PartialEq)]
pub struct PastChat {
    pub conversation: ConversationId,
    pub harness: HarnessId,
    pub account: Option<Account>,
    pub file: Option<Place>,
    pub folder: Place,
    pub project: Option<ProjectId>,
    pub changed: Wall,
    pub chosen: Chosen,
    pub name: Words,
    pub named: bool,
}
pub fn brings_chat(cx: &mut Cx<'_>, past: PastChat) -> Result<(), Refusal> {
    if harness::for_history(cx.model, &past.harness, &past.chosen).as_ref() != Some(&past.chosen) {
        return Err(invalid());
    }
    let rows = &mut cx.model[Sessions].chats;
    if rows.find(&past.conversation).is_some() {
        return Err(invalid());
    }
    let title = if past.name.told().is_empty() {
        Title::Untitled
    } else if past.named {
        Title::User(past.name)
    } else {
        Title::First(past.name)
    };
    rows.insert(
        past.conversation,
        Chat {
            harness: past.harness,
            account: past.account,
            file: past.file,
            folder: past.folder,
            project: past.project,
            created: None,
            changed: past.changed,
            model: past.chosen.model.as_ref().map(|m| Words::new(m.as_str())),
            title,
            chosen: Some(past.chosen),
            gone: true,
            cursor: None,
        },
    );
    Ok(())
}
#[derive(Default)]
pub struct Navigation {
    pub projects: Vec<ProjectId>,
    pub pinned: Vec<ConversationId>,
    pub hidden: Vec<ConversationId>,
    pub current: Option<SessionId>,
    pub page: Option<LeftTab>,
}
pub fn brings_navigation(cx: &mut Cx<'_>, nav: Navigation) -> Result<(), Refusal> {
    let rows = &mut cx.model[Sessions];
    if nav.current.is_some_and(|s| rows.sessions.get(&s).is_none()) || rows.pinned.has_unread() || rows.window_place.has_unread() || !rows.pinned.is_empty() || !rows.hidden.is_empty() {
        return Err(invalid());
    }
    let pinned = nav.pinned.into_iter().map(Listed::Conversation).collect::<Vec<_>>();
    let projects = nav.projects.into_iter().map(Listed::Project).collect::<Vec<_>>();
    for (of, items) in [(PinnedOf::Projects, projects), (PinnedOf::Sessions, pinned)] {
        if items.len() > LISTED_MAX || items.iter().collect::<BTreeSet<_>>().len() != items.len() {
            return Err(invalid());
        }
        if !items.is_empty() {
            rows.pinned.insert(of, items);
        }
    }
    if nav.hidden.len() > LISTED_MAX {
        return Err(invalid());
    }
    for chat in nav.hidden {
        rows.hidden.insert(Listed::Conversation(chat), ());
    }
    shown::restore(cx, nav.current, nav.page);
    mark::begins(cx);
    Ok(())
}
/// Reconstitute only the transient display marks on an offline read. No repairs and no starts.
pub fn offline_marks(cx: &mut Cx<'_>) {
    mark::begins(cx);
}
#[derive(Debug, Clone, PartialEq)]
pub struct StoredDesk {
    pub sessions: BTreeMap<SessionId, Session>,
    pub tabs: BTreeMap<TabId, Tab>,
    pub dormant: BTreeMap<TabId, Dormant>,
    chats: BTreeMap<ConversationId, Chat>,
    pinned: BTreeMap<PinnedOf, Vec<Listed>>,
    hidden: BTreeSet<Listed>,
    at: Option<shown::At>,
    arranged: Option<Arranged>,
    pub held: BTreeSet<Option<ConversationId>>,
}
impl StoredDesk {
    /// Places that need the same ownership checks as the folders of open sessions.
    pub fn history_and_expanded_paths(&self) -> impl Iterator<Item = &Place> {
        self.chats.values().flat_map(|chat| std::iter::once(&chat.folder).chain(&chat.file)).chain(self.arranged.iter().flat_map(|view| &view.expanded))
    }
    pub fn chats(&self) -> usize {
        self.chats.len()
    }
    pub fn pinned(&self) -> usize {
        self.pinned.values().map(Vec::len).sum()
    }
    pub fn current(&self) -> Option<SessionId> {
        self.at.as_ref()?.session
    }
}
pub fn stored_desk(model: &Model) -> StoredDesk {
    let s = &model[Sessions];
    StoredDesk {
        sessions: s.sessions.iter().map(|(k, v)| (*k, v.clone())).collect(),
        tabs: s.tabs.iter().map(|(k, v)| (*k, v.clone())).collect(),
        dormant: s.dormant.iter().map(|(k, v)| (*k, v.clone())).collect(),
        chats: s.chats.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        pinned: s.pinned.iter().map(|(k, v)| (*k, v.clone())).collect(),
        hidden: s.hidden.iter().map(|(k, _)| k.clone()).collect(),
        at: s.window_place.get(&()).cloned(),
        arranged: s.window_arranged.get(&()).cloned(),
        held: harness::resume_holds(model),
    }
}
