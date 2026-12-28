//! The accounts of a harness. **An account is a folder,** and what the user calls it is only its name now: whoever chooses one keeps the
//! folder, and a name that another folder has by now is another account.
//!
//! | Which one a start gets, the first of these | If it isn't there |
//! |---|---|
//! | what whoever starts it says | `not_found` |
//! | what this agent had: it stays on it | `not_found` |
//! | what its project chose | `project_choice_gone` |
//! | what the user chose for everywhere | `not_found` |
//! | what the user started last in this project, and then anywhere | the next one |
//! | what the user's own shell has | |
//!
//! **Never another one in silence:** only what nobody chose is passed over.
//!
//! Antigravity's list is a file that Pi's extension changes, too, so it is only changed under the lock that both take, from what is there by
//! then (`Outside::accounts`). All its Google accounts share **one entry of the system's keychain:** at most one of them uses that, by the
//! rule that the extension has, and every other one keeps its sign-in in its folder. Deckhand never reads that entry. No folder is ever
//! deleted; one that was taken off the list stays in it as such, so that it is still guarded, also by a window that starts anew.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use deckhand_protocol::{
    command::{
        agents::{AccountReply, AgentAccountAdd, AgentAccountRemove, AgentAccountRename, AgentAccountSetDefault, SignIn},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    id::ProjectId,
    text::{AccountName, HarnessId, Line, Wall},
    view::AccountRow,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    Harness, Harnesses,
    adapter::{self, Facts},
    choices, node,
};
use crate::{
    activity::Account,
    engine::{
        Cx, Handle, Outcome, Step, Unasked,
        io::{
            Effect, Guarded, Outside, Pool, Work,
            files::{Files, Inside, Kind, Last, Over, Reach},
        },
        on,
    },
    launch::{self, not_now},
    limits::{ACCOUNT_NAME_CHARS_MAX, ACCOUNTS_BYTES_MAX, ACCOUNTS_FOUND_MAX, ACCOUNTS_MAX},
    model::{Model, place::Place},
    views::See,
    workspace::{self, Held},
};

/// How a harness has accounts: each with a folder of its own.
#[derive(Debug)]
pub struct Accounts {
    /// Names that folder to its program. `None`: its adapter says it in the arguments.
    pub var: Option<&'static str>,
    /// One of these is in the folder of each account that was ever used.
    pub marks: &'static [&'static str],
    /// One of these: its sign-in is in the folder.
    pub sign_ins: &'static [&'static str],
    /// Where the user can have others: a variable that says it, else from the home folder, and how such a folder's name begins.
    pub beside: &'static [(Option<&'static str>, &'static str, &'static str)],
    /// One may be in another one's folder.
    pub nested: bool,
    /// The list of them is in a file that Pi's extension has, too. With this variable a program keeps its sign-in in its folder.
    pub shared: Option<&'static str>,
}
pub static CLAUDE: Accounts = Accounts {
    var: Some("CLAUDE_CONFIG_DIR"),
    marks: &[".claude.json", ".credentials.json"],
    sign_ins: &[".claude.json", ".credentials.json"],
    beside: &[(None, "", ".claude"), (Some("XDG_CONFIG_HOME"), ".config", "claude")],
    nested: true,
    shared: None,
};
/// (Others are only there if the user adds them.)
pub static CODEX: Accounts = Accounts { var: Some("CODEX_HOME"), marks: &["auth.json", "sessions"], sign_ins: &["auth.json"], beside: &[], nested: false, shared: None };
pub static ANTIGRAVITY: Accounts = Accounts {
    var: None,
    marks: &["antigravity-acp/acp_token.json", "antigravity-acp/installation_id", "antigravity-cli/installation_id"],
    sign_ins: &["antigravity-acp/acp_token.json"],
    beside: &[(None, "", ".gemini"), (Some("XDG_CONFIG_HOME"), ".config", "gemini")],
    nested: false,
    shared: Some("AGY_CLI_FORCE_FILE_TOKEN_STORAGE"),
};
const GOOGLE: &str = "oauth-personal";
const ENTERPRISE: &str = "oauth-business";
/// How an account can sign in, and what the user is told of it.
const METHODS: [(&str, &str); 4] = [(GOOGLE, "Google account"), (ENTERPRISE, "Gemini Enterprise"), ("gemini-api-key", "Gemini API key"), ("agent-platform", "Agent Platform (Vertex AI)")];

// ---- what is stored

/// What the user said of an account's folder, of a harness whose list Deckhand has alone. **It stays when they take it off the list:** the
/// folder is guarded as before.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Listed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<AccountName>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}
/// What the user started last. No choice of theirs: any choice counts more.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Used {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<Place>,
    pub at: Wall,
}

// ---- what a worker sees

/// Where a harness's accounts can be, by the environment that programs get now.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Where {
    harness: &'static dyn Harness,
    /// Which one the user's own shell has. Of a shared list: the profile that is always there.
    default: Place,
    /// Where it is if the user has said nothing.
    home: Place,
    beside: Vec<(Place, &'static str)>,
    /// Those that the user added.
    named: Vec<Place>,
    /// Of a shared list: the folder that it is in, with its own profiles.
    list: Option<Place>,
}
/// A folder that is an account's, or could be.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Seen {
    folder: Place,
    /// Without a link on the way.
    real: Place,
    /// `None`: nobody can tell.
    is_there: Option<bool>,
    is_marked: bool,
    has_sign_in: bool,
    is_beside: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Known {
    folders: Vec<Seen>,
    /// Of a shared list. An error: it can't be read, and nobody writes over it.
    list: Option<Result<List, Refusal>>,
}
impl Known {
    fn seen(&self, folder: &Place) -> Option<&Seen> {
        self.folders.iter().find(|it| it.folder == *folder)
    }
    fn is_gone(&self, folder: &Place) -> bool {
        self.seen(folder).is_some_and(|it| it.is_there == Some(false))
    }
}
/// The folder that Antigravity's list is in, with the profiles of ours.
fn lists_folder(model: &Model) -> Result<Place, Refusal> {
    model.engine.data().inside("antigravity").ok_or_else(too_deep)
}
fn too_deep() -> Refusal {
    not_now("The path of Deckhand's folder is too long.")
}
fn of(facts: &Facts) -> Result<&'static Accounts, Refusal> {
    facts.accounts.ok_or_else(|| Refusal::new(ErrorCode::Unsupported, format!("{} has one account, and Deckhand can't give it others.", facts.name)))
}
impl Where {
    fn of(model: &Model, harness: &'static dyn Harness) -> Result<Self, Refusal> {
        let (facts, id) = (harness.facts(), adapter::id(harness));
        let has = of(facts)?;
        let users = model.engine.home().ok_or_else(|| not_now("Deckhand doesn't know your home folder."))?;
        launch::users_have(model, "PATH").ok_or_else(|| not_now("Deckhand doesn't know the environment of your shell yet."))?;
        let said = |var: Option<&str>| Place::new(launch::users_have(model, var?)?).ok();
        let inside = |folder: &Place, way: &str| folder.inside(way).ok_or_else(|| not_now("The path of your home folder is too long."));
        let list = has.shared.map(|_| lists_folder(model)).transpose()?;
        let home = inside(users, facts.home)?;
        let default = if let Some(list) = &list { profile(list, DEFAULT)? } else { said(has.var).unwrap_or_else(|| home.clone()) };
        let beside = has.beside.iter().map(|(var, at, begins)| Ok((said(*var).map_or_else(|| inside(users, at), Ok)?, *begins))).collect::<Result<_, Refusal>>()?;
        let rows = model[Harnesses].accounts.iter().filter(|((its, _), row)| *its == id && row.added);
        Ok(Self { harness, default, home, beside, named: rows.map(|((_, folder), _)| folder.clone()).collect(), list })
    }
    fn has(&self) -> &'static Accounts {
        self.harness.facts().accounts.expect("`of` has asked")
    }
    /// Whether its program makes this folder if it isn't there: the harness's own, and each profile of ours.
    fn makes(&self, folder: &Place) -> bool {
        [&self.default, &self.home].contains(&folder) || self.list.as_ref().is_some_and(|list| list.way_to(folder).is_some())
    }
    fn see(&self, files: &mut dyn Files, folder: &Place, is_beside: bool) -> Seen {
        let mut is = |at: Option<Place>, kinds: &[Kind]| match at.map(|at| files.at(&at, Last::Followed)) {
            Some(Err(why)) if !node::is_nothing(&why) => (None, None),
            Some(Ok(found)) => (Some(found.is.is_some_and(|it| kinds.contains(&it.kind))), Some(found.real)),
            _ => (Some(false), None),
        };
        let shared = self.has().shared.is_some();
        let (is_there, real) = is(Some(folder.clone()), &[Kind::Folder]);
        let mut has_one = |all: &[&str]| all.iter().any(|way| is(folder.inside(way), &[Kind::File, Kind::Folder]).0 == Some(true));
        let is_marked = has_one(self.has().marks);
        let has_sign_in = if shared {
            self.has().sign_ins.iter().any(|name| {
                real.as_ref().and_then(|root| root.inside(name)).is_some_and(|at| files.at(&at, Last::Itself).is_ok_and(|found| found.real == at && found.is.is_some_and(|it| it.kind == Kind::File)))
            })
        } else {
            has_one(self.has().sign_ins)
        };
        // An ancestor can be a link, but not the profile itself. Keep the resolved path for both checks and launch.
        let is_there = is_there.filter(|_| !shared || files.at(folder, Last::Itself).is_ok_and(|found| Some(&found.real) == real.as_ref() && found.is.is_none_or(|it| it.kind == Kind::Folder)));
        Seen { folder: folder.clone(), real: real.unwrap_or_else(|| folder.clone()), is_there, is_marked, has_sign_in, is_beside }
    }
    fn look(&self, outside: &mut dyn Outside) -> Result<Known, Refusal> {
        let files = outside.files();
        let list = self.list.as_ref().map(|folder| List::read(files, folder));
        let mut all = vec![self.default.clone(), self.home.clone()];
        all.extend(self.named.iter().cloned());
        if let (Some(folder), Some(Ok(list))) = (&self.list, &list) {
            for entry in &list.entries {
                all.extend(entry.dir.clone().or(profile(folder, &entry.name).ok()));
            }
            // (a profile of ours that somebody's file has lost is one all the same)
            let ours = folder.inside("profiles").map(|at| folders(files, &at, "")).transpose()?.unwrap_or_default();
            all.extend(ours.into_iter().filter(|it| is_a_name(it.name())));
        }
        let mut found = vec![];
        for (folder, begins) in &self.beside {
            found.extend(folders(files, folder, begins)?);
        }
        let mut once = BTreeSet::new();
        all.retain(|it| once.insert(it.clone()));
        let mut folders: Vec<_> = all.iter().map(|it| self.see(files, it, false)).collect();
        // (one that nobody has used is no account)
        let found = found.iter().filter(|it| once.insert((*it).clone())).map(|it| self.see(files, it, true)).filter(|it| it.is_marked && it.is_there == Some(true));
        folders.extend(found.take(ACCOUNTS_FOUND_MAX));
        Ok(Known { folders, list })
    }
}
/// The folders in this one that are called like that, by their names. An error: nobody can tell.
fn folders(files: &mut dyn Files, folder: &Place, begins: &str) -> Result<Vec<Place>, Refusal> {
    const MOST: usize = 5_000;
    match files.list(folder, &Reach { entries: MOST, depth: 0, enters: &|_| false }) {
        Ok(list) if list.inside != Inside::All => Err(not_now(&format!("Not all of {} could be read.", folder.name()))),
        // (one can be a link: `see` looks where that leads)
        Ok(list) => {
            let named = list.entries.iter().filter(|it| matches!(it.is.kind, Kind::Folder | Kind::Link)).filter_map(|it| it.way.text());
            Ok(named.filter(|name| name.starts_with(begins)).filter_map(|name| folder.inside(name)).collect())
        }
        Err(why) if node::is_nothing(&why) => Ok(vec![]),
        Err(why) => Err(why),
    }
}

/// **All accounts are looked for once more,** and what is new is in Antigravity's list then. Until that is seen the last answer stays.
pub(super) fn anew(cx: &mut Cx<'_>) {
    // (the shell can have another folder by now)
    tells(cx);
    adapter::all(cx.model).iter().for_each(|harness| scans(cx, *harness));
}
/// A start came to nothing: the shared list or a sign-in that it relies on may have changed.
pub(super) fn again(cx: &mut Cx<'_>, harness: &HarnessId) {
    if cx.model[Harnesses].seen.get(harness).is_some_and(|known| known.list.is_some()) {
        adapter::of(cx.model, harness).into_iter().for_each(|harness| scans(cx, harness));
    }
}
fn scans(cx: &mut Cx<'_>, harness: &'static dyn Harness) {
    if let Ok(place) = Where::of(cx.model, harness) {
        _ = cx.begin(on::work(Scans(place.clone())), Scanned(place));
    }
}
/// **A core that begins knows what is in Antigravity's list before its first job,** and so do its guards: the store has nothing of it.
pub(super) fn start(cx: &mut Cx<'_>) {
    let file = lists_folder(cx.model).ok().and_then(|folder| folder.inside(FILE));
    let bytes = file.and_then(|file| cx.own_file(&file, ACCOUNTS_BYTES_MAX).ok().flatten());
    if let Some(list) = bytes.and_then(|bytes| List::parse(&bytes).ok()) {
        for harness in adapter::all(cx.model).iter().filter(|it| it.facts().accounts.is_some_and(|its| its.shared.is_some())) {
            cx.model[Harnesses].lists.insert(adapter::id(*harness), list.clone());
        }
    }
    tells(cx);
}
#[derive(Debug, PartialEq)]
struct Scans(Where);
impl Work for Scans {
    type Made = Known;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<Known, Refusal> {
        self.0.look(outside)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Scanned(Where);
impl Step for Scanned {
    type Came = Known;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Known, Refusal>) -> Outcome<Done> {
        let Ok(known) = came else { return Ok(Done {}.into()) };
        // (the environment or the list can be another one by now, and then somebody else is on the way)
        if Where::of(cx.model, self.0.harness).ok().as_ref() != Some(&self.0) {
            return Ok(Done {}.into());
        }
        let edit = Edit::Sync(self.0.found(cx.model, &known));
        is_known(cx, &self.0, known);
        if !matches!(&edit, Edit::Sync(sync) if sync.adds.is_empty() && sync.drops.is_empty()) {
            _ = cx.begin(on::work(Edits { place: self.0.clone(), of: None, edit }), Synced(self.0));
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Scanned {}
#[derive(Debug, Clone, PartialEq)]
struct Synced(Where);
impl Step for Synced {
    type Came = Known;
    type Reply = Done;
    /// (If Pi is at it, the next look finds the same once more.)
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Known, Refusal>) -> Outcome<Done> {
        if let Ok(known) = came {
            is_known(cx, &self.0, known);
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Synced {}
fn is_known(cx: &mut Cx<'_>, of: &Where, known: Known) {
    let id = adapter::id(of.harness);
    if let Some(Ok(list)) = &known.list {
        cx.model[Harnesses].lists.insert(id.clone(), list.clone());
    }
    cx.model[Harnesses].seen.insert(id.clone(), known);
    tells(cx);
    cx.tell(super::News::Accounts(id));
}
/// **Nobody reads an account's folder as files, and nothing in it is a project.** (The one that the user's own shell has can be one: it is
/// as they made it.) What the user added and removed is in the store or in Antigravity's list, so a core says it before its first job: see
/// `start`. `holds` and `guards` take all such folders at once: whoever knows more of them says them here.
pub(super) fn tells(cx: &mut Cx<'_>) {
    let mut all: BTreeMap<(HarnessId, Place), bool> = BTreeMap::new();
    let mut own = BTreeSet::new();
    let rows = &cx.model[Harnesses].accounts;
    // (what a newer Deckhand has written of one says at least that it is one)
    all.extend(rows.unread().map(|key| (key, false)));
    all.extend(rows.iter().map(|(key, row)| (key.clone(), row.removed)));
    for harness in adapter::all(cx.model).iter().filter(|it| it.facts().accounts.is_some()) {
        let id = adapter::id(*harness);
        // (the last one that could be read: one that is broken now has said it all the same)
        if let Some(list) = cx.model[Harnesses].lists.get(&id) {
            all.extend(list.removed.iter().map(|it| ((id.clone(), it.clone()), true)));
            let folder = lists_folder(cx.model).ok();
            let listed = list.entries.iter().filter_map(|it| it.dir.clone().or_else(|| profile(folder.as_ref()?, &it.name).ok()));
            all.extend(listed.map(|it| ((id.clone(), it), false)));
        }
        if let Some(Known { folders, .. }) = cx.model[Harnesses].seen.get(&id) {
            for it in folders.iter().flat_map(|it| [&it.folder, &it.real]) {
                all.entry((id.clone(), it.clone())).or_insert(false);
            }
        }
        // (while nobody knows the shell's yet, it is the ordinary one)
        own.extend(cx.model.engine.home().and_then(|home| home.inside(harness.facts().home)));
        if let Ok(place) = Where::of(cx.model, *harness) {
            all.extend([&place.default, &place.home].map(|it| ((id.clone(), it.clone()), false)));
            own.extend([place.default, place.home]);
        }
    }
    let held = all.keys().map(|(_, folder)| folder).filter(|it| !own.contains(*it)).map(|it| (Held::Account, it.clone()));
    let held: Vec<_> = held.chain(workspace::chats(cx.model).map(|chats| (Held::Chats, chats.clone()))).collect();
    workspace::holds(cx, held);
    super::AllAbove::publish_roots(cx);
    cx.guards(all.into_iter().map(|((harness, folder), removed)| Guarded { harness, folder, removed }).collect());
}

// ---- Antigravity's list

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct List {
    entries: Vec<Entry>,
    removed: Vec<Place>,
    /// By its name that stays.
    default: Option<String>,
}
#[derive(Debug, Clone, Default, PartialEq)]
struct Entry {
    /// It stays, whatever the account is called: Pi's provider goes by it, and the folder of a profile of ours.
    name: String,
    label: Option<AccountName>,
    /// `None`: a profile of ours.
    dir: Option<Place>,
    method: String,
    source: String,
    storage: String,
    cloud: [bool; 2],
}
impl Entry {
    /// The one that is there also if nobody has written it down.
    fn default_one() -> Self {
        Self { name: DEFAULT.into(), method: GOOGLE.into(), ..Self::default() }
    }
    fn of(it: &Map<String, Value>) -> Self {
        Self {
            name: text(it, "name").into(),
            label: a_label(text(it, "label")),
            dir: Place::new(text(it, "dir")).ok().filter(|_| text(it, "name") != DEFAULT),
            method: if text(it, "method").is_empty() { GOOGLE } else { text(it, "method") }.into(),
            source: text(it, "source").into(),
            storage: text(it, "storage").into(),
            cloud: ["gcpProject", "gcpLocation"].map(|key| !text(it, key).is_empty()),
        }
    }
    /// It is written down as the one that uses the system's keychain.
    fn is_marked(&self) -> bool {
        self.storage == "keyring" && self.method == GOOGLE
    }
    fn needs(&self) -> Option<&'static str> {
        (self.method == ENTERPRISE && self.cloud != [true; 2]).then_some("It needs a cloud project and a location.")
    }
}
const FILE: &str = "accounts.json";
const DEFAULT: &str = "default";
const REMOVED: &str = "removedDirs";
const CHOSEN: &str = "defaultAccount";
const LIST: &str = "accounts";
fn text<'a>(of: &'a Map<String, Value>, key: &str) -> &'a str {
    of.get(key).and_then(Value::as_str).unwrap_or_default().trim()
}
fn profile(list: &Place, name: &str) -> Result<Place, Refusal> {
    list.inside(&format!("profiles/{name}")).ok_or_else(too_deep)
}
/// (As the extension has it: a provider's name ends with it, and a folder is called so.)
fn is_a_name(name: &str) -> bool {
    (1..=32).contains(&name.len()) && !name.starts_with('-') && name.bytes().all(|it| it.is_ascii_lowercase() || it.is_ascii_digit() || it == b'-')
}
impl List {
    fn read(files: &mut dyn Files, folder: &Place) -> Result<Self, Refusal> {
        let file = folder.inside(FILE).ok_or_else(too_deep)?;
        match files.read(&file, ACCOUNTS_BYTES_MAX, Over::Refuse) {
            Ok(read) => Self::parse(&read.bytes),
            Err(why) if node::is_nothing(&why) => Ok(Self::default()),
            Err(why) => Err(Self::trouble(why.message())),
        }
    }
    fn trouble(why: &str) -> Refusal {
        Refusal::new(ErrorCode::NotReadable, format!("The list of Antigravity's accounts can't be read: {why}"))
    }
    fn parse(bytes: &[u8]) -> Result<Self, Refusal> {
        let bad = || Self::trouble("it isn't a valid JSON object. Repair it, or remove it.");
        deckhand_protocol::json::check_quietly(bytes, deckhand_protocol::limits::JSON).map_err(|_| bad())?;
        Self::checked(&serde_json::from_slice(bytes).map_err(|_| bad())?)
    }
    /// Unknown keys belong to the extension. A damaged selection must never become the default.
    fn checked(map: &Map<String, Value>) -> Result<Self, Refusal> {
        let list = Self::of(map);
        let bad = || Self::trouble("repair the account list before changing or using it.");
        if let Some(entries) = map.get(LIST) {
            let rows = entries.as_array().ok_or_else(bad)?;
            if rows.len() != list.entries.len() {
                return Err(bad());
            }
            let mut folders = BTreeSet::new();
            for (row, entry) in rows.iter().zip(&list.entries) {
                if ["method", "storage", "dir", "source", "label", "gcpProject", "gcpLocation"].iter().any(|key| row.get(key).is_some_and(|v| !v.is_string()))
                    || row["name"] != entry.name
                    || !METHODS.iter().any(|(id, _)| *id == entry.method)
                    || !matches!(entry.storage.as_str(), "" | "file" | "keyring")
                    || row.get("dir").is_some() && entry.dir.as_ref().is_none_or(|dir| !folders.insert(dir))
                {
                    return Err(bad());
                }
            }
        }
        if map.get(REMOVED).is_some_and(|v| v.as_array().is_none_or(|dirs| dirs.len() != list.removed.len()))
            || map.get(CHOSEN).is_some_and(|v| v.as_str().is_none_or(|name| name != DEFAULT && !list.entries.iter().any(|it| it.name == name)))
        {
            return Err(bad());
        }
        Ok(list)
    }
    /// (What Deckhand doesn't understand it leaves out here, and keeps in the file.)
    fn of(map: &Map<String, Value>) -> Self {
        let array = |key: &str| map.get(key).and_then(Value::as_array).into_iter().flatten();
        let mut once = BTreeSet::new();
        let entries = array(LIST).filter_map(Value::as_object).filter(|it| is_a_name(text(it, "name")) && once.insert(text(it, "name").to_owned()));
        let removed = array(REMOVED).filter_map(|it| Place::new(it.as_str()?).ok()).collect();
        Self { entries: entries.map(Entry::of).take(ACCOUNTS_MAX).collect(), removed, default: Some(text(map, CHOSEN).to_owned()).filter(|name| !name.is_empty()) }
    }
    /// **The one that uses the system's keychain:** the first Google account marked for it, the default before the others, that has no sign-in
    /// in its folder, for that one counts more. If none is marked it is the default, unless that keeps its own in a file.
    fn holder(&self, has_sign_in: &dyn Fn(&str) -> bool) -> Option<&str> {
        let mut all: Vec<_> = self.entries.iter().filter(|it| it.is_marked()).collect();
        all.sort_by_key(|it| it.name != DEFAULT);
        if !all.is_empty() {
            return all.into_iter().map(|it| &*it.name).find(|name| !has_sign_in(name));
        }
        let default = self.entries.iter().find(|it| it.name == DEFAULT);
        let may = default.is_none_or(|it| it.method == GOOGLE && it.storage != "file");
        (may && !has_sign_in(DEFAULT)).then_some(DEFAULT)
    }
}
impl Where {
    fn folder_of(&self, entry: &Entry) -> Option<Place> {
        entry.dir.clone().or_else(|| profile(self.list.as_ref()?, &entry.name).ok())
    }
    fn holder<'a>(&self, known: &Known, list: &'a List) -> Option<&'a str> {
        let folder = |name: &str| list.entries.iter().find(|it| it.name == name).and_then(|it| self.folder_of(it)).unwrap_or_else(|| self.default.clone());
        list.holder(&|name| known.seen(&folder(name)).is_some_and(|it| it.has_sign_in))
    }
    /// What the list lacks of what is on the disk, and what it has of folders that are gone.
    fn found(&self, model: &Model, known: &Known) -> Sync {
        let (Some(folder), Some(Ok(list))) = (&self.list, &known.list) else { return Sync::default() };
        let real = |at: &Place| known.seen(at).map_or(at, |it| &it.real).clone();
        // (no new one is called for good what another one is called now)
        let called = |it: &Entry| it.label.clone().or_else(|| a_label(&label_of(self.harness.facts(), &self.folder_of(it)?)));
        let mut names: BTreeSet<_> = list.entries.iter().flat_map(|it| [Some(it.name.clone()), called(it).as_ref().map(folded)]).flatten().chain([DEFAULT.into()]).collect();
        let listed: Vec<_> = list.entries.iter().filter_map(|it| self.folder_of(it)).chain([self.default.clone()]).chain(list.removed.iter().cloned()).map(|at| real(&at)).collect();
        let mut has_holder = self.holder(known, list).is_some() || list.entries.iter().any(Entry::is_marked);
        let mut adds = vec![];
        for it in known.folders.iter().filter(|it| it.is_there == Some(true) && !listed.contains(&it.real) && !listed.contains(&it.folder)) {
            let ours = folder.inside("profiles").and_then(|at| at.way_to(&it.folder).map(String::from));
            if let Some(name) = ours {
                names.insert(name.clone());
                adds.push((it.folder.clone(), Entry { name, method: GOOGLE.into(), ..Entry::default() }));
            } else if it.is_marked && (it.is_beside || it.folder == self.home) && may_be_one(model, self.harness, &it.folder, &it.real).is_ok() {
                let label = label_of(self.harness.facts(), &it.folder);
                let name = name_from(&label, &names);
                names.insert(name.clone());
                let takes = !has_holder && it.folder == self.home && !it.has_sign_in;
                has_holder |= takes;
                let storage = if takes { "keyring" } else { "file" };
                adds.push((
                    it.folder.clone(),
                    Entry { name, label: a_label(&label), dir: Some(it.folder.clone()), method: GOOGLE.into(), source: "found".into(), storage: storage.into(), cloud: [false; 2] },
                ));
            }
        }
        let is_gone = |it: &&Entry| list.default.as_ref() != Some(&it.name) && it.source == "found" && !it.is_marked() && it.dir.as_ref().is_some_and(|dir| known.is_gone(dir));
        Sync { adds, drops: list.entries.iter().filter(is_gone).filter_map(|it| Some((it.name.clone(), it.dir.clone()?))).collect() }
    }
}
#[derive(Debug, Clone, Default, PartialEq)]
struct Sync {
    /// Each with its folder.
    adds: Vec<(Place, Entry)>,
    /// Of those that Deckhand found itself. By their names, and each with the folder that is gone: that name can be another's by then.
    drops: Vec<(String, Place)>,
}
#[derive(Debug, Clone, PartialEq)]
enum Edit {
    Sync(Sync),
    Add {
        entry: Entry,
        /// Its folder, also if that is a profile of ours.
        at: Place,
        cloud: [Option<String>; 2],
        /// It is Antigravity's own folder without a sign-in in it: it uses the keychain if no other account does by then.
        may_hold: bool,
    },
    Name(String, String, Option<AccountName>),
    Remove(String, Option<Place>),
    Default(Option<String>),
}
impl Edit {
    /// Changes the list as it is by now, and says whether it did. **Whatever else is in it stays.** An error: somebody was faster.
    fn apply(&self, map: &mut Map<String, Value>, has_sign_in: &dyn Fn(&str) -> bool) -> Result<bool, Refusal> {
        let now = List::of(map);
        let is_held = now.holder(has_sign_in).is_some() || now.entries.iter().any(Entry::is_marked);
        // (what isn't a list there is somebody's all the same)
        let mut list = match map.get(LIST) {
            None => vec![],
            Some(Value::Array(list)) => list.clone(),
            Some(_) => return Err(Refusal::new(ErrorCode::NotReadable, "The list of Antigravity's accounts isn't one. Repair the file, or remove it.")),
        };
        let was = map.clone();
        let is = |it: &Value, name: &str| it.as_object().is_some_and(|it| text(it, "name") == name);
        let make = |it: &Entry| {
            let mut new = Map::from_iter([("name".to_owned(), json!(it.name)), ("method".to_owned(), json!(it.method))]);
            let more =
                [("label", it.label.as_ref().map(|it| it.as_str().to_owned())), ("dir", it.dir.clone().map(String::from)), ("source", Some(it.source.clone())), ("storage", Some(it.storage.clone()))];
            new.extend(more.into_iter().filter_map(|(key, is)| Some((key.to_owned(), json!(is.filter(|it| !it.is_empty())?)))));
            new
        };
        let mut removed: Vec<_> = map.get(REMOVED).and_then(Value::as_array).cloned().unwrap_or_default();
        let is_at = |it: &Value, dir: &Place| it.as_str().and_then(|it| Place::new(it).ok()).as_ref() == Some(dir);
        match self {
            Self::Sync(Sync { adds, drops }) => {
                // (whoever uses the keychain stays, folder or not: the next one would get that sign-in)
                let goes =
                    |it: &Entry| now.default.as_ref() != Some(&it.name) && it.source == "found" && !it.is_marked() && drops.iter().any(|(name, dir)| it.name == *name && it.dir.as_ref() == Some(dir));
                list.retain(|it| !it.as_object().is_some_and(|it| goes(&Entry::of(it))));
                let mut is_held = is_held;
                for (at, it) in adds {
                    let is_there = |its: &Entry| its.name == it.name || it.dir.is_some() && its.dir == it.dir;
                    if now.entries.iter().any(is_there) || now.removed.contains(at) || list.len() >= ACCOUNTS_MAX {
                        continue;
                    }
                    let takes = it.storage == "keyring" && !is_held;
                    is_held |= takes;
                    let storage = if it.storage == "keyring" && !takes { "file".into() } else { it.storage.clone() };
                    list.push(Value::Object(make(&Entry { storage, ..it.clone() })));
                }
            }
            Self::Add { entry, at, cloud, may_hold } => {
                if list.iter().any(|it| is(it, &entry.name)) || entry.dir.is_some() && now.entries.iter().any(|it| it.dir == entry.dir) {
                    return Err(Refusal::new(ErrorCode::AlreadyExists, format!("There is an account {} already.", entry.name)));
                }
                if list.len() >= ACCOUNTS_MAX {
                    return Err(Refusal::new(ErrorCode::NoRoom, format!("There can be {ACCOUNTS_MAX} accounts.")));
                }
                let storage = if *may_hold && !is_held { "keyring" } else { "file" };
                let mut new = make(&Entry { storage: storage.into(), ..entry.clone() });
                new.extend(["gcpProject", "gcpLocation"].into_iter().zip(cloud).filter_map(|(key, is)| Some((key.to_owned(), json!(is.as_ref()?)))));
                list.push(Value::Object(new));
                removed.retain(|it| !is_at(it, at));
            }
            Self::Name(name, method, label) => {
                if !list.iter().any(|it| is(it, name)) {
                    // (one that nobody has written down yet, like the default)
                    list.push(json!({ "name": name, "method": method }));
                }
                let it = list.iter_mut().find(|it| is(it, name)).and_then(Value::as_object_mut).expect("just seen");
                match label {
                    Some(label) => drop(it.insert("label".into(), json!(label))),
                    None => drop(it.remove("label")),
                }
            }
            Self::Remove(name, dir) => {
                if now.holder(has_sign_in) == Some(name) {
                    return Err(holds_the_keychain(name));
                }
                // (it can have become that since Deckhand looked, and nobody else's choice is taken back)
                if now.default.as_ref() == Some(name) {
                    let label = now.entries.iter().find(|it| it.name == *name).and_then(|it| it.label.clone());
                    return Err(choices::is_the_default(&label.or_else(|| a_label(name)).expect("it has a name")));
                }
                list.retain(|it| !is(it, name));
                if let Some(dir) = dir.as_ref().filter(|dir| !removed.iter().any(|it| is_at(it, dir))) {
                    removed.push(json!(String::from(dir.clone())));
                }
            }
            Self::Default(None) => drop(map.remove(CHOSEN)),
            Self::Default(Some(name)) => drop(map.insert(CHOSEN.into(), json!(name))),
        }
        for (key, list) in [(LIST, list), (REMOVED, removed)] {
            if !list.is_empty() || map.contains_key(key) {
                map.insert(key.into(), Value::Array(list));
            }
        }
        Ok(*map != was)
    }
}
fn somebody_was_faster() -> Refusal {
    Refusal::new(ErrorCode::Stale, "Meanwhile somebody has changed the accounts of Antigravity.")
}
fn holds_the_keychain(name: &str) -> Refusal {
    Refusal::new(
        ErrorCode::NotNow,
        format!("This account's sign-in is in the system's keychain, and the next one would get it. Remove it in a Pi tab with `/antigravity remove {name}`: that signs it out first."),
    )
}
#[derive(Debug, PartialEq)]
struct Edits {
    place: Where,
    /// The one that it is about, by its name that stays and its folder: that name can be another's by then.
    of: Option<(String, Place, String)>,
    edit: Edit,
}
impl Work for Edits {
    type Made = Known;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<Known, Refusal> {
        let Self { place, of, mut edit } = self;
        let file = place.list.as_ref().and_then(|list| list.inside(FILE)).expect("only a shared list is a file");
        let before = place.look(outside)?;
        if let Edit::Sync(sync) = &mut edit {
            // (it can be there again)
            sync.drops.retain(|(_, folder)| before.is_gone(folder));
        }
        let has_sign_in = |list: &List, name: &str| {
            let folder = list.entries.iter().find(|it| it.name == name).and_then(|it| place.folder_of(it)).unwrap_or_else(|| place.default.clone());
            before.seen(&folder).is_some_and(|it| it.has_sign_in)
        };
        let mut came = Ok(());
        let mut change = |map: &mut Map<String, Value>| {
            List::checked(map)
                .and_then(|now| {
                    let seen = before.list.as_ref().expect("shared list").as_ref().map_err(Clone::clone)?;
                    if &now != seen {
                        return Err(somebody_was_faster());
                    }
                    if let Some((name, folder, method)) = &of {
                        let implicit = Entry::default_one();
                        let entry = now.entries.iter().find(|it| it.name == *name).or((name == DEFAULT).then_some(&implicit));
                        if !entry.is_some_and(|it| place.folder_of(it).as_ref() == Some(folder) && it.method == *method) {
                            return Err(somebody_was_faster());
                        }
                    }
                    edit.apply(map, &|name| has_sign_in(&now, name))
                })
                .unwrap_or_else(|why| {
                    came = Err(why);
                    false
                })
        };
        outside.accounts(&file, &mut change)?;
        came?;
        place.look(outside)
    }
}

// ---- what they are called

fn a_label(text: &str) -> Option<AccountName> {
    AccountName::new(Line::cleaned(text.trim()).as_str().chars().take(ACCOUNT_NAME_CHARS_MAX).collect::<String>().trim()).ok().filter(|it| !it.as_str().is_empty())
}
/// `.claude-work` is *Work*, and `.claude` itself the harness's own name.
fn label_of(facts: &Facts, folder: &Place) -> String {
    let word = facts.home.trim_start_matches('.');
    let name = folder.name().trim_start_matches('.');
    let rest = name.get(..word.len()).filter(|begins| begins.eq_ignore_ascii_case(word)).map_or(name, |_| &name[word.len()..]).trim_matches(['-', '_', '.', ' ']);
    let mut signs = rest.chars();
    signs.next().map_or_else(|| facts.name.into(), |first| first.to_uppercase().chain(signs).collect())
}
/// A name that stays, and that no other account has, nor is called by.
fn name_from(label: &str, taken: &BTreeSet<String>) -> String {
    let mut name = String::new();
    for sign in label.to_lowercase().chars().take(28) {
        if sign.is_ascii_lowercase() || sign.is_ascii_digit() {
            name.push(sign);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = if name.trim_end_matches('-').is_empty() { "account" } else { name.trim_end_matches('-') };
    [name.to_owned()].into_iter().chain((2..).map(|n| format!("{name}-{n}"))).find(|it| it != DEFAULT && !taken.contains(it)).expect("they never end")
}

// ---- which there are

/// An account as it is now.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct One {
    pub name: AccountName,
    pub folder: Place,
    real: Place,
    /// Nobody has added it: it is the user's own shell's, or stands in the list for good.
    pub(super) is_own: bool,
    /// Its folder isn't there. (Not said of one that its program makes itself.)
    pub is_gone: bool,
    has_sign_in: bool,
    /// Of a shared list: its name that stays, how it signs in, and whether it uses the system's keychain. **By either of its names it is this
    /// one,** and nobody else is called so.
    listed: Option<(String, String, bool)>,
    needs: Option<&'static str>,
}
/// In their order, the one that the user's own shell has first. An error: nobody knows yet, or not any more.
pub(super) fn all(model: &Model, harness: &'static dyn Harness) -> Result<Vec<One>, Refusal> {
    let (place, id) = (Where::of(model, harness)?, adapter::id(harness));
    let facts = harness.facts();
    let looks = || not_now(&format!("Deckhand is still looking for the accounts of {}. Try again in a moment.", facts.name));
    let known = model[Harnesses].seen.get(&id).ok_or_else(looks)?;
    let rows = &model[Harnesses].accounts;
    let mut all: Vec<One> = vec![];
    let list = known.list.as_ref().map(Result::as_ref).transpose().map_err(Clone::clone)?;
    let mut add = |seen: Option<&Seen>, folder: &Place, label: Option<AccountName>, is_own: bool, listed: Option<(String, String, bool)>, needs| {
        let real = seen.map_or(folder, |it| &it.real).clone();
        if all.iter().any(|it| it.real == real || it.folder == *folder) {
            return;
        }
        let own = if is_own { a_label(if listed.is_some() { "Default" } else { facts.name }) } else { a_label(&label_of(facts, folder)) };
        let label = label.or(own).expect("a harness and a folder have names");
        // (what another one is called for good is that one's)
        let is_there = |name: &str| name == DEFAULT || list.is_some_and(|list| list.entries.iter().any(|it| it.name == name));
        let is_anothers = |name: &str| listed.as_ref().is_some_and(|(stays, ..)| stays != name) && is_there(name);
        let is_free = |name: &AccountName| !is_anothers(&folded(name)) && !all.iter().any(|it| is_called(&it.name, name));
        // (two of one name: the later one gets a number)
        let name =
            [label.clone()].into_iter().chain((2..).filter_map(|n| a_label(&format!("{} {n}", label.as_str().chars().take(ACCOUNT_NAME_CHARS_MAX - 4).collect::<String>().trim_end())))).find(is_free);
        let (is_gone, has_sign_in) = (!place.makes(folder) && seen.is_some_and(|it| it.is_there == Some(false)), seen.is_some_and(|it| it.has_sign_in));
        all.push(One { name: name.expect("they never end"), folder: folder.clone(), real, is_own, is_gone, has_sign_in, listed, needs });
    };
    if let Some(list) = list {
        let holder = place.holder(known, list);
        let new = Entry::default_one();
        let default = list.entries.iter().find(|it| it.name == DEFAULT).unwrap_or(&new);
        for it in [default].into_iter().chain(list.entries.iter().filter(|it| it.name != DEFAULT)) {
            let Some(folder) = place.folder_of(it) else { continue };
            let label = it.label.clone().or_else(|| if it.dir.is_none() && it.name != DEFAULT { a_label(&label_of(facts, &folder)) } else { None });
            add(known.seen(&folder), &folder, label, it.name == DEFAULT, Some((it.name.clone(), it.method.clone(), holder == Some(&it.name))), it.needs());
        }
        return Ok(all);
    }
    let row = |folder: &Place| rows.get(&(id.clone(), folder.clone()));
    let label = |folder: &Place| row(folder).and_then(|it| it.name.clone());
    add(known.seen(&place.default), &place.default, label(&place.default), true, None, None);
    let is_one = |it: &&Seen| match row(&it.folder) {
        Some(row) if row.removed => false,
        Some(row) if row.added => true,
        _ => it.is_there == Some(true) && (it.folder == place.home || it.is_beside && may_be_one(model, harness, &it.folder, &it.real).is_ok()),
    };
    known.folders.iter().filter(is_one).for_each(|it| add(Some(it), &it.folder, label(&it.folder), false, None, None));
    Ok(all)
}
/// As names are compared.
fn folded(name: &AccountName) -> String {
    name.as_str().trim().to_lowercase()
}
fn is_called(one: &AccountName, other: &AccountName) -> bool {
    folded(one) == folded(other)
}
/// The one that somebody means. An error names those that there are.
pub(super) fn find(model: &Model, harness: &'static dyn Harness, name: &AccountName) -> Result<One, Refusal> {
    let has = || Refusal::new(ErrorCode::NotFound, format!("There is no account {name} of {}.", harness.facts().name));
    of(harness.facts()).map_err(|_| has())?;
    let all = all(model, harness)?;
    let stays = |it: &&One| it.listed.as_ref().is_some_and(|(stays, ..)| stays == name.as_str());
    let found = all.iter().find(stays).or_else(|| all.iter().find(|it| is_called(&it.name, name)));
    let names = || all.iter().map(|it| it.name.as_str()).collect::<Vec<_>>().join(", ");
    found.cloned().ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no account {name} of {}. There are: {}.", harness.facts().name, names())))
}

// ---- which one a start gets

/// Who chose it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum From {
    /// Whoever started it, just now.
    Said,
    /// It had it before.
    Before,
    Profile,
    Project,
    Everywhere,
    /// Nobody: it is what the user started last.
    Last,
    /// Nobody: it is the harness's own.
    Own,
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Picked {
    pub account: Account,
    pub from: From,
    /// **What its program gets, whatever the user's shell has:** the folder's variable, or that it has none, for the harness's own home.
    pub sets: Vec<(&'static str, Option<String>)>,
    /// What the user has to know of it.
    pub warns: Option<Line>,
    pub sure: Option<Sure>,
}
impl Picked {
    /// Keep the user's spelling for selection, but never let a changed ancestor redirect a shared launch.
    pub(super) fn for_program(&self) -> Account {
        let mut account = self.account.clone();
        if let Some(shared) = self.sure.as_ref().and_then(|sure| sure.shares.as_ref()) {
            account.folder = shared.real.clone();
        }
        account
    }
}
/// Profile selection, not evidence of a successful sign-in. Only the agent can report that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedAccount {
    pub name: String,
    pub method: String,
    pub holds: bool,
    pub own_file: bool,
    /// When the profile's name goes through a link, bind retained conversations to its destination too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resolved: Option<Place>,
}
pub fn shared_account(model: &Model, harness: &'static dyn Harness, folder: &Place) -> Result<SharedAccount, Refusal> {
    let one = all(model, harness)?.into_iter().find(|one| one.folder == *folder && !one.is_gone).ok_or_else(somebody_was_faster)?;
    if model[Harnesses].seen.get(&adapter::id(harness)).and_then(|known| known.seen(folder)?.is_there).is_none() {
        return Err(somebody_was_faster());
    }
    let (name, method, holds) = one.listed.ok_or_else(somebody_was_faster)?;
    Ok(SharedAccount { name, method, holds, own_file: one.has_sign_in, resolved: (one.real != one.folder).then_some(one.real) })
}
/// What a worker makes sure of right before the start.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Sure {
    /// It is said if this account's folder isn't there. `None`: its program makes it itself.
    gone: Option<Refusal>,
    shares: Option<Shares>,
}
/// Of a shared list: what the account was as somebody chose it, and is to be still. **Its folder and its name can be the same, and whoever
/// runs in it another one:** a program without a sign-in of its own takes the keychain's.
#[derive(Debug, Clone, PartialEq)]
struct Shares {
    place: Where,
    real: Place,
    /// The one that stays.
    name: String,
    called: Line,
    method: String,
    holds: bool,
    has_sign_in: bool,
}
fn lacks(name: &Line, what: &str) -> Refusal {
    Refusal::new(ErrorCode::NotNow, format!("{name}: {what}"))
}
impl Shares {
    fn check(&self, outside: &mut dyn Outside, folder: &Place) -> Result<(), Refusal> {
        let known = self.place.look(outside)?;
        let list = known.list.as_ref().expect("a shared list is read").as_ref().map_err(Clone::clone)?;
        let default = Entry::default_one();
        let now = list.entries.iter().find(|it| it.name == self.name).or((self.name == DEFAULT).then_some(&default));
        let now = now.filter(|it| self.place.folder_of(it).as_ref() == Some(folder) && it.method == self.method).ok_or_else(somebody_was_faster)?;
        // (a yes to one is no yes to another)
        if (self.place.holder(&known, list) == Some(&self.name)) != self.holds || known.seen(folder).is_none_or(|it| it.real != self.real || it.is_there.is_none()) {
            return Err(somebody_was_faster());
        }
        match now.needs() {
            Some(needs) => Err(lacks(&self.called, needs)),
            None if self.has_sign_in && !known.seen(folder).is_some_and(|it| it.has_sign_in) => Err(lacks(&self.called, "Its sign-in isn't there any more.")),
            None => Ok(()),
        }
    }
}
impl Sure {
    pub fn check(&self, outside: &mut dyn Outside, folder: &Place) -> Result<(), Refusal> {
        if let Some(gone) = &self.gone {
            let is = outside.files().at(folder, Last::Followed);
            match is {
                Ok(found) if found.is.as_ref().is_some_and(|it| it.kind == Kind::Folder) => {}
                Err(why) if !node::is_nothing(&why) => return Err(why),
                _ => return Err(gone.clone()),
            }
        }
        self.shares.as_ref().map_or(Ok(()), |shares| shares.check(outside, folder))
    }
}
pub(super) struct Asks<'a> {
    pub said: Option<&'a AccountName>,
    /// That it had: by its folder.
    pub before: Option<&'a Account>,
    pub project: Option<(ProjectId, &'a Account)>,
    pub everywhere: Option<&'a Account>,
    pub place: Option<ProjectId>,
}
/// `None`: this harness has none to choose from.
pub(super) fn pick(model: &Model, harness: &'static dyn Harness, asks: &Asks<'_>) -> Result<Option<Picked>, Refusal> {
    let facts = harness.facts();
    let Some(has) = facts.accounts else {
        return asks.said.map_or(Ok(None), |name| find(model, harness, name).map(|_| None));
    };
    let place = Where::of(model, harness)?;
    let id = adapter::id(harness);
    let all = all(model, harness);
    let gone = |name: &Line| Refusal::new(ErrorCode::NotFound, format!("The account {name} of {} isn't there any more. Add it again, or choose another one.", facts.name));
    let by_folder = |it: &Account| all.as_ref().ok().map(|all| all.iter().find(|one| one.folder == it.folder && !one.is_gone).cloned());
    let named = |name: &AccountName| Line::cleaned(name.as_str());
    // (one whose name is another's by now is still this folder. Until the accounts are known a worker looks)
    let chosen = |it: &Account, why: Refusal| match by_folder(it) {
        Some(None) => Err(why),
        Some(Some(one)) => Ok((Account { name: named(&one.name), folder: one.folder.clone() }, Some(why), Some(one))),
        None => Ok((it.clone(), Some(why), None)),
    };
    let (from, (account, gone, one)) = if let Some(name) = asks.said {
        let one = find(model, harness, name)?;
        let why = gone(&named(&one.name));
        if one.is_gone {
            return Err(why);
        }
        (From::Said, (Account { name: named(&one.name), folder: one.folder.clone() }, Some(why), Some(one)))
    } else if let Some(it) = asks.before {
        let is_removed = || matches!(model[Harnesses].accounts.find(&(id.clone(), it.folder.clone())), Some(Err(_)) | Some(Ok(Listed { removed: true, .. })));
        if is_removed() {
            return Err(gone(&it.name));
        }
        match chosen(it, gone(&it.name)) {
            // (the user's shell had it, and has another one since: a worker looks whether it is still there)
            Err(why) if has.shared.is_none() => (From::Before, (it.clone(), Some(why), None)),
            came => (From::Before, came?),
        }
    } else if let Some((project, it)) = asks.project {
        (From::Project, chosen(it, choices::account_gone(project, &id, &it.name))?)
    } else if let Some(it) = asks.everywhere.cloned().or_else(|| the_lists_own(model, &id, all.as_ref().ok()?)) {
        (From::Everywhere, chosen(&it, gone(&it.name))?)
    } else {
        let last = [asks.place.map(Some), Some(None)].into_iter().flatten().filter_map(|place| model[Harnesses].last.get(&(place, id.clone()))?.account.clone());
        let last: Vec<_> = last.collect();
        // (while nobody knows them, nobody takes another one than the last in silence)
        let all = if last.iter().all(|it| *it == place.default) { all.as_deref().unwrap_or_default() } else { all.as_deref().map_err(Clone::clone)? };
        let one = last.iter().find_map(|last| all.iter().find(|it| it.folder == *last && !it.is_gone));
        let (from, one) = one.map_or((From::Own, all.first()), |one| (From::Last, Some(one)));
        let own = || Account { name: Line::cleaned(facts.name), folder: place.default.clone() };
        (from, (one.map_or_else(own, |one| Account { name: named(&one.name), folder: one.folder.clone() }), None, one.cloned()))
    };
    if let Some(needs) = one.as_ref().and_then(|it| it.needs) {
        return Err(lacks(&account.name, needs));
    }
    // (also if the shell says the same: a job has nothing of the user's environment)
    let mut sets = vec![];
    if let Some(var) = has.var.filter(|_| account.folder != place.home || place.default != place.home) {
        sets.push((var, (account.folder != place.home).then(|| account.folder.clone().into())));
    }
    let (mut shares, mut warns) = (None, None);
    if let Some(var) = has.shared {
        // (which one uses the keychain nobody guesses)
        let one = one.map_or_else(|| self::all(model, harness).and_then(|all| all.into_iter().find(|it| it.folder == account.folder).ok_or_else(|| not_now("This account isn't known yet."))), Ok)?;
        let (name, method, holds) = one.listed.expect("it is in the list");
        // (a program without a sign-in in its folder looks in the keychain, whatever it was told)
        let rides = method == GOOGLE && !holds && !one.has_sign_in;
        warns = rides.then(|| Line::cleaned(&format!("{} has no sign-in of its own yet: until it has, it can run as the account in the system's keychain.", account.name)));
        sets.push((var, (!holds).then(|| "1".into())));
        shares = Some(Shares { place: place.clone(), real: one.real, name, called: account.name.clone(), method, holds, has_sign_in: one.has_sign_in });
    }
    let gone = gone.filter(|_| !place.makes(&account.folder));
    let sure = (gone.is_some() || shares.is_some()).then_some(Sure { gone, shares });
    Ok(Some(Picked { account, from, sets, warns, sure }))
}
/// What the user chose for everywhere in a list that isn't ours alone.
fn the_lists_own(model: &Model, id: &HarnessId, all: &[One]) -> Option<Account> {
    let list = model[Harnesses].seen.get(id)?.list.as_ref()?.as_ref().ok()?;
    let one = all.iter().find(|it| it.listed.as_ref().is_some_and(|(name, ..)| list.default.as_ref() == Some(name)))?;
    Some(Account { name: Line::cleaned(one.name.as_str()), folder: one.folder.clone() })
}
/// The user has started one themselves.
pub(super) fn used(cx: &mut Cx<'_>, harness: &HarnessId, project: Option<ProjectId>, account: Option<&Account>) {
    let last = Used { account: account.map(|it| it.folder.clone()), at: cx.now().wall };
    for place in [project, None].into_iter().collect::<BTreeSet<_>>() {
        // (a row that a newer Deckhand wrote stays its own)
        if !matches!(cx.model[Harnesses].last.find(&(place, harness.clone())), Some(Err(_))) {
            cx.model[Harnesses].last.insert((place, harness.clone()), last.clone());
        }
    }
}

// ---- what may be one

/// Whether this folder may be an account's. **All that is in one is guarded like a sign-in,** so nothing of the user's may be in it, and
/// nothing of another harness.
fn may_be_one(model: &Model, harness: &'static dyn Harness, folder: &Place, real: &Place) -> Result<(), Refusal> {
    let no = |why: &str| Err(Refusal::new(ErrorCode::BadArguments, format!("{why} Choose the account's own folder.")));
    let is_in = |other: &Place| [folder, real].iter().any(|it| it.way_to(other).is_some());
    let homes = model.engine.homes();
    if homes.into_iter().flatten().any(is_in) {
        return no("This is your home folder, or above it.");
    }
    if is_in(model.engine.data()) {
        return no("Deckhand's own folder is in it.");
    }
    if workspace::chats(model).is_some_and(is_in) {
        return no("The folder of your chats is in it.");
    }
    if [folder, real].iter().any(|it| workspace::is_around_a_project(model, it)) {
        return no("One of your projects is in it.");
    }
    for other in adapter::all(model).iter().filter(|it| it.facts().accounts.is_some()) {
        let is_same = *other == harness;
        if is_same && harness.facts().accounts.is_some_and(|it| it.nested) {
            continue;
        }
        let Ok(place) = Where::of(model, *other) else { continue };
        let id = adapter::id(*other);
        let rows = model[Harnesses].accounts.iter().filter(|((its, _), _)| *its == id).map(|((_, folder), _)| folder);
        let known = model[Harnesses].seen.get(&id);
        // (those that nobody has added, too, and those that were taken off the list: what is in one stays that account's)
        let seen = known.iter().flat_map(|known| &known.folders).map(|it| &it.folder);
        let listed = model[Harnesses].lists.get(&id).into_iter().flat_map(|list| list.entries.iter().filter_map(|it| it.dir.as_ref()).chain(&list.removed));
        let profiles = place.list.as_ref().and_then(|list| list.inside("profiles"));
        let overlaps = |it: &Place| {
            let its_real = known.and_then(|known| known.seen(it)).map_or(it, |it| &it.real);
            let is_it = is_same && (it == folder || its_real == real);
            !is_it && [it, its_real].iter().any(|it| is_in(it) || [folder, real].iter().any(|own| it.way_to(own).is_some()))
        };
        if [&place.default, &place.home].into_iter().chain(rows).chain(seen).chain(listed).chain(&profiles).any(overlaps) {
            return no(&format!("It is, holds or is in the folder of an account of {}.", other.facts().name));
        }
    }
    Ok(())
}

// ---- the commands

fn shared(model: &Model, harness: &HarnessId) -> Result<(&'static dyn Harness, Where), Refusal> {
    let harness = adapter::of(model, harness)?;
    Ok((harness, Where::of(model, harness)?))
}
/// (Neither what another one is called nor the name that it has for good.)
fn free_name(all: &[One], name: &AccountName, but: Option<&Place>) -> Result<(), Refusal> {
    let is_its = |it: &One| is_called(&it.name, name) || it.listed.as_ref().is_some_and(|(stays, ..)| *stays == folded(name));
    let is_taken = all.iter().any(|it| Some(&it.folder) != but && is_its(it));
    if is_taken { Err(Refusal::new(ErrorCode::AlreadyExists, format!("Another account is called {name}."))) } else { Ok(()) }
}
fn wants_label(label: &AccountName) -> Result<Option<AccountName>, Refusal> {
    if label.as_str().trim().chars().count() > ACCOUNT_NAME_CHARS_MAX {
        return Err(Refusal::new(ErrorCode::BadArguments, format!("A name can have {ACCOUNT_NAME_CHARS_MAX} signs.")));
    }
    Ok(a_label(label.as_str()))
}
impl Handle<Harnesses> for AgentAccountAdd {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AccountReply> {
        let (harness, place) = shared(cx.model, &self.harness)?;
        let bad = |why: &str| Refusal::new(ErrorCode::BadArguments, why);
        let is_shared = place.list.is_some();
        if !is_shared && (self.name.is_some() || self.sign_in.is_some()) {
            return Err(bad("Only an account of Antigravity has a `name` that stays and a `sign_in`."));
        }
        let folder = self.folder.as_ref().map(|it| Place::new(it.as_str())).transpose().map_err(|_| bad("`folder` has to be a whole path."))?;
        if folder.is_none() && (!is_shared || self.name.is_none()) {
            return Err(bad(if is_shared { "Say its `folder`, or for a new profile the `name` that it keeps." } else { "Say its `folder`." }));
        }
        let label = self.label.as_ref().map(wants_label).transpose()?.flatten();
        if let Some(label) = &label {
            free_name(&all(cx.model, harness)?, label, None)?;
        }
        if self.name.as_ref().is_some_and(|name| !is_a_name(name.as_str())) {
            return Err(bad("`name` can have 32 signs: small letters, digits and `-`, and it doesn't begin with one."));
        }
        let (method, cloud) = signs_in(self.sign_in.as_ref())?;
        cx.wait(on::work(Beholds { place, folder: folder.clone() }), Adds { harness, folder, label, name: self.name.map(|it| it.as_str().into()), method, cloud })
    }
}
/// How it signs in, and its cloud project and location.
fn signs_in(how: Option<&SignIn>) -> Result<(String, [Option<String>; 2]), Refusal> {
    let method = how.map_or(GOOGLE, |it| it.method.as_str().trim());
    if !METHODS.iter().any(|(name, _)| *name == method) {
        return Err(Refusal::new(ErrorCode::BadArguments, format!("`method` can be {}.", METHODS.map(|(name, _)| name).join(", "))));
    }
    let cloud = how.map_or([None, None], |it| [&it.cloud_project, &it.cloud_location].map(|it| it.as_ref().map(|it| it.as_str().trim().to_owned()).filter(|it| !it.is_empty())));
    if method == ENTERPRISE && !cloud.iter().all(Option::is_some) {
        return Err(Refusal::new(ErrorCode::BadArguments, "Gemini Enterprise needs both `cloud_project` and `cloud_location`."));
    }
    Ok((method.into(), cloud))
}
/// Looks at all accounts, and at a folder that is to be one.
#[derive(Debug, PartialEq)]
struct Beholds {
    place: Where,
    folder: Option<Place>,
}
impl Work for Beholds {
    type Made = (Known, Option<Seen>);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let known = self.place.look(outside)?;
        let folder = self.folder.map(|it| self.place.see(outside.files(), &it, false));
        Ok((known, folder))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Adds {
    harness: &'static dyn Harness,
    folder: Option<Place>,
    label: Option<AccountName>,
    name: Option<String>,
    method: String,
    cloud: [Option<String>; 2],
}
impl Step for Adds {
    type Came = (Known, Option<Seen>);
    type Reply = AccountReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<AccountReply> {
        let Self { harness, folder, label, name, method, cloud } = self;
        let (known, seen) = came?;
        let (id, place) = (adapter::id(harness), Where::of(cx.model, harness)?);
        is_known(cx, &place, known.clone());
        let all = all(cx.model, harness)?;
        if let Some(label) = &label {
            free_name(&all, label, None)?;
        }
        if let Some(seen) = &seen {
            if seen.is_there != Some(true) {
                return Err(Refusal::new(ErrorCode::NotFound, "There is no such folder."));
            }
            if let Some(one) = all.iter().find(|it| it.folder == seen.folder || it.real == seen.real) {
                return Err(Refusal::new(ErrorCode::AlreadyExists, format!("It is the account {} already.", one.name)));
            }
            may_be_one(cx.model, harness, &seen.folder, &seen.real)?;
        }
        if let Some(list) = &place.list {
            let names: BTreeSet<_> = all.iter().flat_map(|it| [Some(folded(&it.name)), it.listed.as_ref().map(|(stays, ..)| stays.clone())]).flatten().collect();
            if folder.as_ref().is_some_and(|it| list.way_to(it).is_some()) {
                return Err(Refusal::new(ErrorCode::BadArguments, "This is one of Deckhand's own profiles, and those are in the list by themselves."));
            }
            let auto = || label.as_ref().map(|it| it.as_str().to_owned()).or(folder.as_ref().map(|it| label_of(harness.facts(), it))).unwrap_or_default();
            let name = name.unwrap_or_else(|| name_from(&auto(), &names));
            if names.contains(&name) {
                return Err(Refusal::new(ErrorCode::AlreadyExists, format!("There is an account {name} already.")));
            }
            let may_hold = method == GOOGLE && folder.as_ref() == Some(&place.home) && seen.is_some_and(|it| !it.has_sign_in);
            let source = if folder.is_some() { "added" } else { "" };
            let entry = Entry { name: name.clone(), label, dir: folder, method, source: source.into(), ..Entry::default() };
            let at = place.folder_of(&entry).ok_or_else(too_deep)?;
            return cx.wait(on::work(Edits { place: place.clone(), of: None, edit: Edit::Add { entry, at, cloud, may_hold } }), Edited { place, name });
        }
        let folder = folder.expect("`run` has asked");
        let count = cx.model[Harnesses].accounts.iter().filter(|((its, _), _)| *its == id).count();
        if count >= ACCOUNTS_MAX && cx.model[Harnesses].accounts.get(&(id.clone(), folder.clone())).is_none() {
            return Err(Refusal::new(ErrorCode::NoRoom, format!("There can be {ACCOUNTS_MAX} accounts.")));
        }
        change(cx, &id, &folder, |row| {
            (row.added, row.removed) = (true, false);
            row.name = label.or(row.name.take());
        })?;
        let mut known = known;
        known.folders.retain(|it| it.folder != folder);
        known.folders.extend(seen);
        is_known(cx, &place, known);
        let one = self::all(cx.model, harness)?.into_iter().find(|it| it.folder == folder).expect("it was just added");
        Ok(AccountReply { account: one.name, tab: None }.into())
    }
}
/// (One that a newer Deckhand has written stays as it is.)
fn change(cx: &mut Cx<'_>, id: &HarnessId, folder: &Place, to: impl FnOnce(&mut Listed)) -> Result<(), Refusal> {
    let rows = &mut cx.model[Harnesses].accounts;
    let key = (id.clone(), folder.clone());
    let mut row = match rows.find(&key) {
        Some(Err(_)) => return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand has written what this account is, and this one can't read it.")),
        found => found.and_then(Result::ok).cloned().unwrap_or_default(),
    };
    to(&mut row);
    rows.insert(key, row);
    super::AllAbove::publish_roots(cx);
    cx.tell(super::News::Accounts(id.clone()));
    cx.lasts();
    Ok(())
}
/// Antigravity's list was changed for somebody. `name`: the one that it was about.
#[derive(Debug, Clone, PartialEq)]
struct Edited {
    place: Where,
    name: String,
}
impl Step for Edited {
    type Came = Known;
    type Reply = AccountReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Known, Refusal>) -> Outcome<AccountReply> {
        is_known(cx, &self.place, came?);
        let one = all(cx.model, self.place.harness)?.into_iter().find(|it| it.listed.as_ref().is_some_and(|(name, ..)| *name == self.name));
        one.map(|it| AccountReply { account: it.name, tab: None }.into()).ok_or_else(somebody_was_faster)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Changed(Where);
impl Step for Changed {
    type Came = Known;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Known, Refusal>) -> Outcome<Done> {
        is_known(cx, &self.0, came?);
        Ok(Done {}.into())
    }
}
impl Handle<Harnesses> for AgentAccountRename {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (harness, place) = shared(cx.model, &self.harness)?;
        let one = find(cx.model, harness, &self.account)?;
        // (without one it is called by its folder again)
        let label = wants_label(&self.label)?;
        if let Some(label) = &label {
            free_name(&all(cx.model, harness)?, label, Some(&one.folder))?;
        }
        if let Some((name, method, _)) = one.listed {
            return cx.wait(on::work(Edits { place: place.clone(), of: Some((name.clone(), one.folder, method.clone())), edit: Edit::Name(name, method, label) }), Changed(place));
        }
        change(cx, &self.harness, &one.folder, |row| row.name = label)?;
        Ok(Done {}.into())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Removing {
    key: (HarnessId, Place),
    operation: crate::engine::UnitNo,
    place: Where,
}
impl Step for Removing {
    type Came = Known;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Known, Refusal>) -> Outcome<Done> {
        let known = came?;
        assert_eq!(cx.model[Harnesses].removing.remove(&self.key), Some((self.operation, None)));
        is_known(cx, &self.place, known);
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: crate::engine::GivenUp, _: &Refusal) {
        let now = cx.now().mono;
        if let Some((operation, at)) = cx.model[Harnesses].removing.change(&self.key)
            && *operation == self.operation
        {
            *at = Some(now);
        }
    }
}
/// An unanswered worker can still write. Forget the old scan only once even a timed-out worker is through.
pub(super) fn reconcile(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let due: Vec<_> = cx.model[Harnesses].removing.iter().filter(|(_, (_, at))| at.is_some_and(|at| at <= now)).map(|(key, (op, _))| (key.clone(), *op)).collect();
    for (key, op) in due {
        if cx.is_at_work(|step: &Removing| step.operation == op && step.key == key) {
            cx.model[Harnesses].removing.insert(key, (op, Some(now.after(Duration::from_secs(1)))));
        } else {
            cx.model[Harnesses].removing.remove(&key);
            cx.model[Harnesses].seen.remove(&key.0);
            if let Ok(harness) = adapter::of(cx.model, &key.0) {
                scans(cx, harness);
            }
        }
    }
}
pub(super) fn available(model: &Model, id: &HarnessId, folder: &Place) -> Result<(), Refusal> {
    if model[Harnesses].removing.get(&(id.clone(), folder.clone())).is_some() {
        return Err(Refusal::new(ErrorCode::Busy, "This account is being removed."));
    }
    Ok(())
}
impl Handle<Harnesses> for AgentAccountRemove {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (harness, place) = shared(cx.model, &self.harness)?;
        let one = find(cx.model, harness, &self.account)?;
        if one.is_own {
            return Err(Refusal::new(ErrorCode::BadArguments, format!("{} stays: it is what {} has without Deckhand.", one.name, harness.facts().name)));
        }
        choices::nobody_chose(&cx.see(), &self.harness, &one.folder)?;
        if let Some((name, method, holds)) = one.listed {
            if holds {
                return Err(holds_the_keychain(&name));
            }
            let is_chosen = matches!(cx.model[Harnesses].seen.get(&self.harness), Some(Known { list: Some(Ok(list)), .. }) if list.default.as_ref() == Some(&name));
            if is_chosen {
                return Err(choices::is_the_default(&one.name));
            }
            // (a folder that is gone needs no guard)
            let dir = (!one.is_gone).then(|| one.folder.clone());
            let key = (self.harness, one.folder.clone());
            available(cx.model, &key.0, &key.1)?;
            let operation = cx.unit();
            cx.model[Harnesses].removing.insert(key.clone(), (operation, None));
            return cx.wait(on::work(Edits { place: place.clone(), of: Some((name.clone(), one.folder, method)), edit: Edit::Remove(name, dir) }), Removing { key, operation, place });
        }
        change(cx, &self.harness, &one.folder, |row| (row.added, row.removed) = (false, true))?;
        let last = &mut cx.model[Harnesses].last;
        last.change_each(|(_, its), row| row.account = row.account.take().filter(|it| *its != self.harness || *it != one.folder));
        tells(cx);
        Ok(Done {}.into())
    }
}
impl Handle<Harnesses> for AgentAccountSetDefault {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (harness, place) = shared(cx.model, &self.harness)?;
        let one = self.account.as_ref().map(|name| find(cx.model, harness, name)).transpose()?;
        if let Some(gone) = one.as_ref().filter(|it| it.is_gone) {
            return Err(Refusal::new(ErrorCode::NotFound, format!("The folder of {} isn't there.", gone.name)));
        }
        if place.list.is_some() {
            let of = one
                .and_then(|it| {
                    let (name, method, _) = it.listed?;
                    Some((name, it.folder, method))
                })
                .filter(|(name, ..)| name != DEFAULT);
            return cx.wait(on::work(Edits { place: place.clone(), edit: Edit::Default(of.as_ref().map(|(name, ..)| name.clone())), of }), Changed(place));
        }
        // (the shell's own is what holds without a choice, whichever that is by then)
        let account = one.filter(|it| !it.is_own).map(|it| Account { name: Line::cleaned(it.name.as_str()), folder: it.folder });
        choices::set_default_account(cx, &self.harness, account)?;
        Ok(Done {}.into())
    }
}

// ---- who sees them

pub(super) fn rows(see: &See<'_>) -> Vec<AccountRow> {
    let mut rows = vec![];
    for harness in adapter::all(see.model).iter().filter(|it| it.facts().accounts.is_some()) {
        let (Ok(all), id) = (all(see.model, *harness), adapter::id(*harness)) else { continue };
        let chosen = choices::default_account(see.model, &id).cloned().or_else(|| the_lists_own(see.model, &id, &all));
        let chosen = chosen.filter(|chosen| all.iter().any(|it| it.folder == chosen.folder));
        for one in &all {
            let method = one.listed.as_ref().map(|(_, method, _)| METHODS.iter().find(|(name, _)| name == method).map_or(&**method, |(_, words)| words));
            let holds = one.listed.as_ref().is_some_and(|(_, _, holds)| *holds);
            let problem = if one.is_gone { Some("Its folder isn't there.") } else { one.needs };
            // (what is in the keychain nobody has looked at. Who has signed in where stays on this machine)
            let is_google = one.listed.as_ref().is_some_and(|(_, method, _)| method == GOOGLE);
            let signed_in = if one.has_sign_in { Some(true) } else { (is_google && !holds).then_some(false) }.filter(|_| !see.is_elsewhere());
            rows.push(AccountRow {
                harness: id.clone(),
                account: one.name.clone(),
                is_default: chosen.as_ref().map_or(one.is_own, |chosen| one.folder == chosen.folder),
                can_remove: !one.is_own && !holds,
                signed_in,
                method: method.map(Line::cleaned),
                models: None,
                folder: see.only_here(one.folder.told()),
                problem: problem.map(Line::cleaned),
            });
        }
    }
    rows
}
/// For a list to choose from: none if there is only one.
pub(super) fn names(model: &Model, harness: &'static dyn Harness) -> Option<Vec<AccountName>> {
    let all = all(model, harness).ok().filter(|all| all.len() > 1)?;
    Some(all.into_iter().filter(|it| !it.is_gone).map(|it| it.name).collect())
}
pub(super) fn name_of(model: &Model, harness: &'static dyn Harness, folder: &Place) -> Option<AccountName> {
    all(model, harness).ok()?.into_iter().find(|it| it.folder == *folder).map(|it| it.name)
}
pub(super) fn check(model: &Model) {
    for ((harness, folder), row) in model[Harnesses].accounts.iter() {
        assert!(!(row.added && row.removed), "{harness} has an account that is in the list and isn't: {folder:?}");
    }
    for (harness, known) in model[Harnesses].seen.iter() {
        let Some(Ok(list)) = &known.list else { continue };
        let Ok(place) = adapter::of(model, harness).and_then(|harness| Where::of(model, harness)) else { continue };
        let holder = place.holder(known, list);
        assert!(holder.is_none_or(|name| list.entries.iter().find(|it| it.name == name).is_none_or(|it| it.method == GOOGLE)), "only a Google account is in the keychain");
    }
}

#[cfg(test)]
mod proofs;
