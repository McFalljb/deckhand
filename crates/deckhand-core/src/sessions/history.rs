//! One history for every viewer. A worker finds the files, then reads a batch at a time. No scan belongs to a selected project.

use super::{
    Sessions, Viewer, agents, shown, sidebar,
    titles::{self, Cursor, Title},
};
use crate::{
    activity::{self, Account},
    engine::{
        Cx, GivenUp, Handle, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Files, Inside, Kind, Last},
        },
        on,
    },
    harness,
    model::{
        Model,
        place::{Place, Words},
    },
    policy,
    views::{self, See},
    workspace::{self, Reading},
};
use deckhand_files::transcript::{Harness, antigravity, copilot};
use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::desk::{ConversationInfo, ConversationInfoReply, Done},
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId, ProjectId, TabId},
    message::{CallWhat, CopyText},
    policy::Reach,
    table::Table,
    text::{HarnessId, Line, Text, Wall},
    view::ConversationRow,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

/// The folder in which one account keeps conversations. The account is identified by folder, not by display name.
#[derive(Debug, Clone, PartialEq)]
pub struct ConversationsIn {
    pub harness: HarnessId,
    pub account: Option<Account>,
    pub folder: Place,
    pub format: Harness,
}
/// A file an indexer may open with `Files::chat`. Includes helpers, which have no row of their own in history.
#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    pub of: ConversationsIn,
    pub file: Place,
}
/// The last completed listing. None until the first one; a failed scan never proves a file is gone.
pub fn transcripts(model: &Model) -> Option<&[Transcript]> {
    model[Sessions].files.get(&()).map(|it| it.as_slice())
}

/// Who answers `project.rescan`, also at startup and when a window comes back.
pub struct Conversations;
impl workspace::Above for Conversations {
    fn reads_again(&self, cx: &mut Cx<'_>, reading: Reading) -> bool {
        let roots = cx.model[Sessions].homes.get(&()).cloned().unwrap_or_else(|| homes(cx.model));
        if roots.is_empty() {
            return false;
        }
        scan(cx, reading, roots);
        true
    }
}
fn homes(model: &Model) -> Vec<ConversationsIn> {
    harness::account_homes(model)
        .into_iter()
        .filter_map(|(harness, account, home)| {
            let format = Harness::named(harness.as_str())?;
            Some(ConversationsIn { harness, account, folder: home.inside(format.chats_in())?, format })
        })
        .collect()
}
/// All account folders, when the harnesses have found them or the user has changed one.
pub fn conversations_in(cx: &mut Cx<'_>, roots: Vec<ConversationsIn>) {
    cx.model[Sessions].homes.insert((), roots.clone());
    scan(cx, workspace::reads(cx), roots);
}
fn scan(cx: &mut Cx<'_>, reading: Reading, roots: Vec<ConversationsIn>) {
    if let Some(before) = cx.model[Sessions].reading.insert((), reading)
        && before != reading
    {
        let why = Refusal::new(ErrorCode::Stale, "The conversation folders changed. A newer scan has begun.");
        let _ = workspace::seen_all(cx, before, vec![], Err(why));
    }
    if let Err(why) = cx.begin(on::work(Discover(roots)), Found(reading)) {
        finish(cx, reading, Err(why));
    }
}

/// The project is known only after `workspace` has verified the conversation's folder. Its id follows a move.
pub(super) fn hear(cx: &mut Cx<'_>, news: &crate::model::News) {
    if let Some(harness::News::Accounts(id)) = news.of()
        && Harness::named(id.as_str()).is_some()
    {
        let roots = homes(cx.model);
        if cx.model[Sessions].homes.get(&()) != Some(&roots) {
            conversations_in(cx, roots);
        }
    }
    if let Some(workspace::News::Added(project)) = news.of()
        && let Ok(folder) = workspace::folder_of(cx.model, *project).cloned()
    {
        let ids: Vec<_> = cx.model[Sessions].chats.iter().filter(|(_, chat)| chat.project.is_none() && chat.folder == folder).map(|(id, _)| id.clone()).collect();
        for id in ids {
            cx.model[Sessions].chats.change(&id).expect("listed").project = Some(*project);
        }
    }
    let Some(activity::News::Saw { agent, seen }) = news.of() else { return };
    let Some(fact) = &seen.conversation else { return };
    let Some(tab) = agents::tab_of(cx.model, *agent).filter(|tab| !agents::is_atlas(cx.model, *tab)) else { return };
    let Some(its) = harness::started(cx.model, *agent) else { return };
    if its.conversation.as_ref() != Some(&fact.conversation) {
        return;
    }
    let id = &fact.conversation;
    let old = match cx.model[Sessions].chats.find(id) {
        Some(Ok(chat)) if chat.harness == its.harness && Account::same(chat.account.as_ref(), its.account.as_ref()) => Some(chat),
        Some(_) => return, // Not ours to change, or stored by a newer core.
        None => None,
    };
    let register = fact.file.is_some() && old.is_none_or(|chat| chat.gone && chat.harness.as_str() != "claude");
    let retry = old.is_some_and(|chat| chat.cursor.is_none()) && cx.model[Sessions].reported.get(&tab) != Some(id);
    let found = (register || retry).then(|| workspace::Seen { folder: its.folder.clone(), oldest: Some(its.began), newest: Some(cx.now().wall) });
    if register {
        let Some(file) = fact.file.as_ref().and_then(|path| Place::new(path.as_str()).ok()) else { return };
        // This path is only for display. Only discovery in a harness folder can publish a transcript or authorize a read.
        let now = workspace::reads(cx);
        if old.is_some() {
            let chat = cx.model[Sessions].chats.change(id).expect("just seen");
            chat.gone = false;
            if chat.file.as_ref() != Some(&file) {
                chat.file = Some(file);
                chat.cursor = None;
            }
        } else {
            let chat = Chat {
                harness: its.harness.clone(),
                account: its.account.clone(),
                file: Some(file),
                folder: its.folder.clone(),
                project: workspace::project_at(cx.model, &its.folder),
                chosen: harness::remembered(cx.model, its),
                created: Some(its.began),
                changed: cx.now().wall,
                model: its.chosen.model.as_ref().map(|name| Words::new(name.as_str())),
                title: Title::First(cx.model[Sessions].tab(tab).expect("its tab").title.clone()),
                cursor: None,
                gone: false,
            };
            cx.model[Sessions].chats.insert(id.clone(), chat);
        }
        cx.model[Sessions].read.insert(id.clone(), now);
    }
    if register || fact.resumed == Some(true) {
        titles::sync(cx, id);
    }
    if let Some(found) = found
        && workspace::seen(cx, vec![found]).is_ok()
    {
        cx.model[Sessions].reported.insert(tab, id.clone());
    }
}

/// Metadata and its checkpoint go into the same transaction. A missing volume keeps its history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Chat {
    pub harness: HarnessId,
    pub account: Option<Account>,
    pub file: Option<Place>,
    pub folder: Place,
    pub project: Option<ProjectId>,
    pub created: Option<Wall>,
    pub changed: Wall,
    pub model: Option<Words>,
    pub title: Title,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<harness::Chosen>,
    #[serde(default)]
    pub gone: bool,
    #[serde(default)]
    pub(super) cursor: Option<Box<Cursor>>,
}
impl Chat {
    pub fn verified(&self) -> bool {
        self.harness.as_str() != "claude" || self.cursor.is_some()
    }
    /// History has one row per id. An unnamed account must not choose between two owners of it.
    pub fn needs_account(&self, model: &Model) -> bool {
        self.harness.as_str() == "claude"
            && transcripts(model).is_some_and(|files| {
                files.iter().any(|it| {
                    it.of.harness == self.harness
                        && self.file.as_ref().is_some_and(|file| it.file.name() == file.name())
                        && it.of.account.as_ref().map(|it| &it.folder) != self.account.as_ref().map(|it| &it.folder)
                })
            })
    }
    pub fn pi_named(&self) -> bool {
        self.harness.as_str() == "pi" && self.cursor.as_ref().is_some_and(|it| it.reader().has_session_info())
    }
    pub fn folder<'a>(&'a self, model: &'a Model) -> &'a Place {
        self.project.and_then(|id| workspace::folder_of(model, id).ok()).unwrap_or(&self.folder)
    }
    pub fn project(&self, model: &Model) -> Option<ProjectId> {
        workspace::project_at(model, self.folder(model))
    }
    pub fn at(&self, see: &See<'_>) -> Reach {
        let Caller::Agent { agent, .. } = see.who else { return Reach::AllLocal };
        if agent.machine.is_some() {
            return Reach::PairedMachines;
        }
        let own = policy::origin(see.model, agent).and_then(|it| it.project);
        policy::between(see.model, own, self.project(see.model))
    }
    pub fn other_account(&self, see: &See<'_>) -> bool {
        let Caller::Agent { agent, .. } = see.who else { return false };
        activity::account_of(see.model, *agent).is_none_or(|(harness, account)| *harness == self.harness && account != self.account.as_ref().map(|it| &it.folder))
    }
    fn row(&self, see: &See<'_>, id: &ConversationId) -> ConversationRow {
        let folder = self.folder(see.model);
        let listed = sidebar::Listed::Conversation(id.clone());
        let pinned = see.model[Sessions].pinned.get(&sidebar::PinnedOf::Sessions).and_then(|items| items.iter().position(|it| *it == listed)).map(|n| n as u32);
        let account = self.account.as_ref().and_then(|it| {
            harness::accounts(see.model, &self.harness)
                .ok()
                .and_then(|all| all.into_iter().find(|one| one.folder == it.folder))
                .map(|one| one.name)
                .or_else(|| Some(it.name.clone()))
                .and_then(|name| name.as_str().parse().ok())
        });
        ConversationRow {
            conversation: id.clone(),
            harness: self.harness.clone(),
            title: see.line(&self.title.words(see.model, self)),
            changed: self.changed,
            hidden: see.model[Sessions].hidden.get(&listed).is_some(),
            gone: self.gone,
            pinned,
            created: self.created,
            project: self.project(see.model),
            folder: see.file_of(folder),
            account,
            model: self.model.as_ref().map(|it| see.line(it)),
        }
    }
}

pub(super) fn live(model: &Model, id: &ConversationId) -> Option<(TabId, AgentId)> {
    model[Sessions].tabs.iter().find_map(|(tab, row)| {
        let agent = row.agent.as_ref()?.agent;
        (harness::started(model, agent)?.conversation.as_ref() == Some(id)).then_some((*tab, agent))
    })
}
pub(super) fn missing() -> Refusal {
    Refusal::new(ErrorCode::NotFound, "There is no such conversation.")
}
pub(super) fn find<'a>(see: &See<'a>, id: &ConversationId) -> Result<&'a Chat, Refusal> {
    let chat = see.model[Sessions].chats.get(id).ok_or_else(missing)?;
    if live(see.model, id).is_some_and(|(tab, _)| !agents::may_see(see, tab)) {
        return Err(missing());
    }
    Ok(chat)
}
/// History is not the selection: every caller filters the same snapshot by their own rights and project.
pub fn history(see: &See<'_>) -> Option<Table<ConversationId, ConversationRow>> {
    let sessions = &see.model[Sessions];
    let hidden: BTreeSet<_> =
        sessions.tabs.iter().filter(|(tab, _)| !agents::may_see(see, **tab)).filter_map(|(_, row)| harness::started(see.model, row.agent.as_ref()?.agent)?.conversation.as_ref()).collect();
    let all = see.who.is_user() || views::may_look(see, Reach::AllLocal);
    let rows = sessions.chats.iter().filter(|(id, chat)| !hidden.contains(*id) && !chat.other_account(see) && (all || views::may_look(see, chat.at(see))));
    Some(Table(rows.map(|(id, chat)| (id.clone(), chat.row(see, id))).collect()))
}

// ---- disk

/// Work per batch, and entries on a listing, including the folders. A partial list never removes anything.
const BATCH: usize = 32;
const ENTRIES: usize = 200_000;
#[derive(Debug, PartialEq)]
struct Discover(Vec<ConversationsIn>);
struct Listing {
    files: Vec<Transcript>,
    whole: Result<(), Refusal>,
}
impl Work for Discover {
    type Made = Listing;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Listing, Refusal> {
        let mut list = Listing { files: vec![], whole: Ok(()) };
        for root in self.0 {
            if let Err(why) = root.list(outside.files(), &mut list.files) {
                list.whole = Err(why);
            }
        }
        Ok(list)
    }
}
impl ConversationsIn {
    fn list(mut self, files: &mut dyn Files, into: &mut Vec<Transcript>) -> Result<(), Refusal> {
        let found = files.at(&self.folder, Last::Itself)?;
        // A harness that was never used has no directory. A directory that exists but cannot be listed is different.
        if found.is.is_none() {
            return Ok(());
        }
        let invalid = || Refusal::new(ErrorCode::NotReadable, "A conversation folder could not be read in full.");
        if let Some(account) = &self.account {
            let home = files.at(&account.folder, Last::Followed)?;
            if !home.is.is_some_and(|it| it.kind == Kind::Folder) || found.real != home.real.inside(self.format.chats_in()).ok_or_else(invalid)? {
                return Err(invalid());
            }
        }
        if !found.is.is_some_and(|it| it.kind == Kind::Folder) {
            return Err(invalid());
        }
        self.folder = found.real;
        let format = self.format;
        let reach = files::Reach { depth: format.depth(), entries: ENTRIES, enters: &|way| way.text().is_some_and(|way| format.enters(way)) };
        let list = files.list(&self.folder, &reach)?;
        let mut whole = list.inside == Inside::All;
        for entry in list.entries {
            whole &= !matches!(entry.inside, Some(Inside::More | Inside::Unreadable));
            if entry.is.kind != Kind::File {
                continue;
            }
            let Some(way) = entry.way.text() else { continue };
            if (format == Harness::Antigravity && way == antigravity::LIST || format.chat_at(way).is_some())
                && let Some(file) = self.folder.inside(way)
            {
                into.push(Transcript { of: self.clone(), file });
            }
        }
        if whole { Ok(()) } else { Err(invalid()) }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Found(Reading);
impl Step for Found {
    type Came = Listing;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Listing, Refusal>) -> Outcome<Done> {
        if self.still(cx) {
            let Listing { files, whole } = came?;
            let prior: BTreeMap<_, _> = cx.model[Sessions].chats.iter().filter(|(_, it)| it.cursor.is_some()).filter_map(|(id, it)| Some((it.file.clone()?, id.clone()))).collect();
            let next = Next { reading: self.0, files: Arc::new(files), prior: Arc::new(prior), at: 0, whole };
            next.begin(cx)?;
        }
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, why: &Refusal) {
        finish(cx, self.0, Err(why.clone()));
    }
}
impl Unasked for Found {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Sessions].reading.get(&()) == Some(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Next {
    reading: Reading,
    files: Arc<Vec<Transcript>>,
    prior: Arc<BTreeMap<Place, ConversationId>>,
    at: usize,
    whole: Result<(), Refusal>,
}
impl Next {
    fn begin(mut self, cx: &mut Cx<'_>) -> Result<(), Refusal> {
        if self.at == self.files.len() {
            if self.whole.is_ok() {
                cx.model[Sessions].files.insert((), self.files);
            }
            finish(cx, self.reading, self.whole);
            return Ok(());
        }
        let end = self.files.len().min(self.at + BATCH);
        let batch = self.files[self.at..end]
            .iter()
            .map(|it| {
                let old = self
                    .prior
                    .get(&it.file)
                    .and_then(|id| cx.model[Sessions].chats.get(id))
                    .filter(|chat| chat.harness == it.of.harness && Account::same(chat.account.as_ref(), it.of.account.as_ref()));
                (it.clone(), old.and_then(|it| it.cursor.clone()))
            })
            .collect();
        self.at = end;
        cx.begin(on::work(ReadChats(batch)), self)
    }
}
#[derive(Debug, PartialEq)]
struct ReadChats(Vec<(Transcript, Option<Box<Cursor>>)>);
struct Batch {
    chats: Vec<(ConversationId, Chat)>,
    whole: Result<(), Refusal>,
}
impl Work for ReadChats {
    type Made = Batch;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Batch, Refusal> {
        let mut batch = Batch { chats: vec![], whole: Ok(()) };
        for (file, cursor) in self.0 {
            if outside.cancelled() {
                return Err(Refusal::new(ErrorCode::Cancelled, "Reading conversations stopped."));
            }
            if let Err(why) = file.read(outside.files(), cursor.as_deref(), &mut batch.chats) {
                batch.whole = Err(why);
            }
        }
        Ok(batch)
    }
}
impl Transcript {
    fn read(self, files: &mut dyn Files, old: Option<&Cursor>, out: &mut Vec<(ConversationId, Chat)>) -> Result<(), Refusal> {
        let Transcript { of: ConversationsIn { format, harness, account, folder: root }, file } = self;
        let row = |folder: Place, title: Title, ns: i64| Chat {
            harness: harness.clone(),
            account: account.clone(),
            file: Some(file.clone()),
            folder,
            project: None,
            chosen: None,
            created: None,
            changed: Wall::at(ns / 1_000_000),
            model: None,
            title,
            cursor: None,
            gone: false,
        };
        let mut stream = files.chat(&file, &root)?;
        let is = stream.is()?;
        if format == Harness::Antigravity {
            const LIST_MAX: usize = 64 << 20;
            let invalid = || Refusal::new(ErrorCode::NotReadable, "Antigravity's conversation list couldn't be read.");
            if is.size > LIST_MAX as u64 {
                return Err(invalid());
            }
            for item in antigravity::chats(stream.part(0, LIST_MAX)?).map_err(|_| invalid())? {
                if item.parent.is_some() {
                    continue;
                }
                let (Ok(id), Some(folder)) = (ConversationId::named(&item.conversation), item.folder.as_deref().and_then(|f| Place::new(f).ok())) else { continue };
                let title = item.title.map_or(Title::Untitled, |it| Title::Goal(Words::new(&it.cut(200))));
                out.push((id, row(folder, title, item.written)));
            }
            return Ok(());
        }
        let Some(named) = root.way_to(&file).and_then(|way| format.chat_at(way)).filter(|it| it.helper.is_none()) else { return Ok(()) };
        let cursor = Cursor::read(format, &mut *stream, &is, old, file.name().ends_with(".zst"))?;
        drop(stream);
        let reader = cursor.reader();
        let about = reader.about();
        if reader.is_a_persons() == Some(false) || reader.is_a_persons().is_none() && !(format == Harness::Pi && about.conversation.is_some()) {
            return Ok(());
        }
        let beside = || {
            if format != Harness::Copilot {
                return None;
            }
            let path = file.folder()?.inside("workspace.yaml")?;
            let mut file = files.chat(&path, &root).ok()?;
            let bytes = file.part(0, 64 << 10).ok()?;
            let text = std::str::from_utf8(&bytes).ok()?;
            let folder = copilot::folder_of_workspace(text)?;
            Place::new(&folder).ok()
        };
        let Some(folder) = about.folder.as_deref().and_then(|folder| Place::new(folder).ok()).or_else(beside) else { return Ok(()) };
        if format == Harness::Claude && about.conversation.as_ref() != Some(&named.conversation) {
            return Ok(());
        }
        let Ok(id) = ConversationId::named(about.conversation.as_deref().unwrap_or(&named.conversation)) else { return Ok(()) };
        let mut chat = row(folder, Title::from(reader), is.written);
        chat.created = about.started.map(|s| Wall::at(s.saturating_mul(1000)));
        chat.model = about.model.as_ref().map(|it| Words::new(Line::cleaned(it).as_str()));
        chat.cursor = Some(Box::new(cursor));
        out.push((id, chat));
        Ok(())
    }
}
impl Step for Next {
    type Came = Batch;
    type Reply = Done;
    fn go_on(mut self, cx: &mut Cx<'_>, came: Result<Batch, Refusal>) -> Outcome<Done> {
        if self.still(cx) {
            let batch = came?;
            self.whole = self.whole.and(batch.whole);
            for (id, chat) in batch.chats {
                accept(cx, self.reading, id, chat);
            }
            self.begin(cx)?;
        }
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, why: &Refusal) {
        finish(cx, self.reading, Err(why.clone()));
    }
}
impl Unasked for Next {
    fn still(&self, cx: &Cx<'_>) -> bool {
        Found(self.reading).still(cx)
    }
}
fn accept(cx: &mut Cx<'_>, reading: Reading, id: ConversationId, mut chat: Chat) {
    // A live report or acknowledged rename after discovery began is newer than this entire batch.
    if cx.model[Sessions].read.get(&id) > Some(&reading) {
        return;
    }
    // An id alone is not evidence that an account, file or project moved. A renamed account stays the same folder.
    if let Some(old) = cx.model[Sessions].chats.get(&id)
        && (old.harness.as_str() == "claude" || chat.harness.as_str() == "claude")
        && (old.harness != chat.harness
            || old.account.as_ref().map(|it| &it.folder) != chat.account.as_ref().map(|it| &it.folder)
            || old.folder != chat.folder
            || old.cursor.is_some() && old.file != chat.file)
    {
        return;
    }
    let previous = cx.model[Sessions].read.insert(id.clone(), reading);
    if let Some(old) = cx.model[Sessions].chats.find(&id) {
        let Ok(old) = old else { return };
        let same = old.account.as_ref().map(|it| &it.folder) == chat.account.as_ref().map(|it| &it.folder) && old.harness == chat.harness;
        if previous == Some(reading) {
            let size = |chat: &Chat| chat.cursor.as_ref().map_or(0, |it| it.size());
            let better = if same { size(old) > size(&chat) } else { old.changed >= chat.changed };
            if better {
                return;
            }
        }
        if same {
            chat.chosen.clone_from(&old.chosen);
            if matches!(old.title, Title::User(_)) && !chat.pi_named() {
                chat.title = old.title.clone();
            }
            if chat.folder == old.folder {
                chat.project = old.project;
            }
        }
    }
    if chat.chosen.is_none()
        && let Some((_, agent)) = live(cx.model, &id)
        && let Some(its) = harness::started(cx.model, agent)
        && its.harness == chat.harness
        && Account::same(its.account.as_ref(), chat.account.as_ref())
        && its.folder == chat.folder
    {
        chat.chosen = harness::remembered(cx.model, its);
    }
    chat.project = chat.project(cx.model);
    if cx.model[Sessions].chats.get(&id) == Some(&chat) {
        return;
    }
    cx.model[Sessions].chats.insert(id.clone(), chat);
    titles::sync(cx, &id);
}
fn finish(cx: &mut Cx<'_>, reading: Reading, whole: Result<(), Refusal>) {
    if !Found(reading).still(cx) {
        return;
    }
    cx.model[Sessions].reading.remove(&());
    if whole.is_ok() {
        let sessions = &mut cx.model[Sessions];
        let gone: Vec<_> = sessions.chats.iter().filter(|(id, it)| !it.gone && sessions.read.get(id) < Some(&reading)).map(|(id, _)| id.clone()).collect();
        for id in gone {
            sessions.chats.change(&id).expect("seen").gone = true;
        }
    }
    let found = cx.model[Sessions]
        .chats
        .iter()
        .filter(|(id, _)| cx.model[Sessions].read.get(id) >= Some(&reading))
        .map(|(_, it)| workspace::Seen { folder: it.folder(cx.model).clone(), oldest: it.created, newest: Some(it.changed) })
        .collect();
    let _ = workspace::seen_all(cx, reading, found, whole);
}

// ---- facts that the user can copy
pub(super) fn date(at: Wall) -> String {
    jiff::Timestamp::from_millisecond(at.ms()).map_or_else(|_| at.ms().to_string(), |time| time.to_string())
}
fn info(see: &See<'_>, id: &ConversationId) -> Result<ConversationInfoReply, Refusal> {
    let chat = find(see, id)?;
    if chat.other_account(see) {
        return Err(missing());
    }
    let row = chat.row(see, id);
    let file = chat.file.as_ref().and_then(|file| see.host(file)).filter(|_| chat.harness.as_str() != "claude" || see.who.is_user());
    let folder = see.file(chat.folder(see.model));
    let used = live(see.model, id).and_then(|(tab, _)| shown::at(see.model, Viewer::of(see)).used(see.model[Sessions].tab(tab).ok()?.session));
    let mut block = String::new();
    for (key, value) in [
        ("conversation", Some(id.to_string())),
        ("harness", Some(row.harness.to_string())),
        ("title", Some(row.title.to_string())),
        ("file", file.as_ref().map(ToString::to_string)),
        ("folder", Some(folder.to_string())),
        ("project", row.project.map(|it| it.to_string())),
        ("created", row.created.map(date)),
        ("changed", Some(date(row.changed))),
        ("used", used.map(date)),
        ("model", row.model.as_ref().map(ToString::to_string)),
    ] {
        if let Some(value) = value {
            block += &format!("{key}: {}\n", Line::cleaned(&value));
        }
    }
    let longest = block.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    let text = Text::new(format!("{fence}conversation\n{block}{fence}")).expect("only a few lines");
    Ok(ConversationInfoReply {
        conversation: id.clone(),
        harness: row.harness,
        title: row.title,
        folder,
        text,
        file,
        project: row.project,
        created: row.created,
        changed: Some(row.changed),
        used,
        model: row.model,
    })
}
impl Handle<Sessions> for ConversationInfo {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let chat = find(&cx.see(), &self.conversation)?;
        if chat.other_account(&cx.see()) {
            return Err(missing());
        }
        Ok(Target::new(chat.at(&cx.see()), Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ConversationInfoReply> {
        let reply = info(&cx.see(), &self.conversation)?;
        if self.copy == Some(true) {
            if !matches!(cx.caller, Caller::UserHere {}) {
                return Err(Refusal::new(ErrorCode::UserOnly, "Only the user here may put text on this machine's clipboard."));
            }
            return cx.wait(on::call(None, CallWhat::CopyText(CopyText { text: reply.text.clone() })), Copied(reply));
        }
        Ok(reply.into())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Copied(ConversationInfoReply);
impl Step for Copied {
    type Came = Done;
    type Reply = ConversationInfoReply;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<ConversationInfoReply> {
        came?;
        Ok(self.0.into())
    }
}
