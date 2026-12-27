//! What is known of a page. Its address and title are stored, and who opened its tab. All else the window says of it, and that is gone with
//! the window: the tab stands there with its address, and the page is loaded once somebody looks at it.
//!
//! An address and a title are the page's own words, so here they lose what they may not have before anybody is told them.

use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, Ipv6Addr},
    ops::Bound,
};

use deckhand_protocol::{
    caller::Caller,
    command::pages::PageState,
    error::{ErrorCode, Refusal},
    id::{AgentId, PluginId, SessionId, TabId},
    limits::URL_BYTES_MAX,
    message::PageNews,
    number::Count,
    table::Table,
    text::{FileArg, FileKind, Line, WebAddress, unseen},
    view::{BrowserTab, PageAsks, TabRow, TabShows},
};
use serde::{Deserialize, Serialize};

use super::TabHost;
use crate::{
    activity,
    engine::{Cx, LinkId},
    model::{
        Model,
        place::{Place, Words},
    },
    sessions::{Kind, Sessions},
    views::See,
};

pub const BLANK: &str = "about:blank";

/// What is there of it without a window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// Without a name or a password in it.
    pub address: Words,
    /// Empty until the page has one.
    pub title: Words,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_by: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_by_plugin: Option<PluginId>,
}
impl Page {
    pub fn new(address: &str, by: &Caller) -> Self {
        let opened_by = if let Caller::Agent { agent, .. } = by { Some(*agent) } else { None };
        let opened_by_plugin = if let Caller::Plugin { plugin } = by { Some(plugin.clone()) } else { None };
        Self { address: Words::new(&told(address)), title: Words::new(""), opened_by, opened_by_plugin }
    }
    /// A browser writes the slash of the root path even when the card left it out.
    pub fn same_address(&self, other: &Self) -> bool {
        let root = |s: &str| s.split_once("://").is_some_and(|(_, host)| !host.contains(['/', '?', '#']));
        let (a, b) = (self.address.told(), other.address.told());
        a == b || root(a) && b.strip_suffix('/') == Some(a) || root(b) && a.strip_suffix('/') == Some(b)
    }
    /// A page without a title goes by its address.
    pub fn title(&self) -> &str {
        match (self.title.told(), self.address.told()) {
            ("", BLANK) => "New tab",
            ("", address) => address.split_once("://").map_or(address, |(_, rest)| rest),
            (title, _) => title,
        }
    }
}
/// How many recent report numbers are kept in order before folding older ones into `floor`.
const SEEN_MAX: usize = 256;

/// What the window has said of it last. Its address stands in `Page`.
#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    /// The window's link: its reports are numbered for as long as that is there. (An older window's is gone before a newer one says anything.)
    pub(super) link: LinkId,
    pub(super) number: Count,
    /// The last report by which the user had the page and hadn't before, or the other way round.
    pub(super) handed: Count,
    /// The newest report already folded out of `seen`, and its loaded document (if any).
    floor: Option<(Count, Option<Count>)>,
    /// How many document/unload transitions were already folded into `floor`.
    folded: u64,
    /// The last three folded report numbers where the loaded document or unload state changed.
    last_changes: [Option<Count>; 3],
    /// Recent reports by their number: `Some(document)` when loaded, `None` when unloaded or waiting.
    seen: BTreeMap<Count, Option<Count>>,
    pub page: BrowserTab,
}
impl Open {
    fn is_loaded(page: &BrowserTab) -> bool {
        !matches!(page.page, PageState::Unloaded | PageState::Waiting)
    }
    /// The current report number and loaded document, if any.
    pub fn at(&self) -> (Count, Option<Count>) {
        (self.number, self.loaded())
    }
    /// The currently loaded document, or `None` while unloaded or waiting.
    pub fn loaded(&self) -> Option<Count> {
        self.seen.get(&self.number).copied().flatten()
    }
    /// How many transitions between loaded documents and unloaded states happened after `since`.
    pub fn changes_since(&self, since: Option<(Count, Option<Count>)>) -> u64 {
        let (mut prev, mut count, start) = match since {
            None => (self.floor.map(|(_, state)| state).unwrap_or(None), self.folded, Bound::Unbounded),
            Some((at, state)) => match self.floor {
                Some((floor, floor_state)) if floor >= at => {
                    let after = self.last_changes.into_iter().filter(|n| n.is_some_and(|n| n > at)).count() as u64;
                    (floor_state, after, Bound::Unbounded)
                }
                _ => (state, 0, Bound::Excluded(at)),
            },
        };
        for (_, &state) in self.seen.range((start, Bound::Unbounded)) {
            if state != prev {
                count += 1;
                prev = state;
            }
        }
        count
    }
    fn record(&mut self, number: Count, state: Option<Count>) {
        if let Some((floor, floor_state)) = self.floor
            && number <= floor
        {
            if number < floor || state != floor_state {
                self.folded = self.folded.saturating_add(1);
                self.last_changes = [self.last_changes[1], self.last_changes[2], Some(floor)];
            }
            return;
        }
        self.seen.entry(number).or_insert(state);
        while self.seen.len() > SEEN_MAX {
            let Some((oldest, next)) = self.seen.pop_first() else { break };
            let prev = self.floor.map(|(_, state)| state).unwrap_or(None);
            if next != prev {
                self.folded += 1;
                self.last_changes = [self.last_changes[1], self.last_changes[2], Some(oldest)];
            }
            self.floor = Some((oldest, next));
        }
    }
}
/// The window says how a page is. Of two reports the one with the higher number counts, whichever came last.
pub fn report(cx: &mut Cx<'_>, it: PageNews) {
    let Some(link) = cx.model.engine.window() else { return };
    let its = &mut cx.model[TabHost];
    let Some(known) = its.pages.get(&it.tab) else { return };
    let doc_state = Open::is_loaded(&it.page).then_some(it.document);
    if let Some(before) = its.open.get(&it.tab)
        && it.number <= before.number
    {
        let below_floor = before.floor.is_some_and(|(floor, floor_state)| it.number < floor || (it.number == floor && doc_state != floor_state));
        if (below_floor || (before.floor.is_none_or(|(floor, _)| it.number > floor) && !before.seen.contains_key(&it.number)))
            && let Some(open) = its.open.change(&it.tab)
        {
            open.record(it.number, doc_state);
        }
        return;
    }
    let before = its.open.get(&it.tab);
    let had = before.is_some_and(|open| open.page.taken_over == Some(true));
    let handed = if had == (it.page.taken_over == Some(true)) { before.map_or(Count::default(), |open| open.handed) } else { it.number };
    let (floor, folded, last_changes, seen) = before.map_or((None, 0, [None; 3], BTreeMap::new()), |open| (open.floor, open.folded, open.last_changes, open.seen.clone()));
    let (mut page, mut now) = (it.page, known.clone());
    // (one that isn't loaded can have no address to say, and is still at the one that it had)
    if !page.url.is_empty() {
        now.address = Words::new(&told(&page.url));
        if now.opened_by_plugin.is_none() || now.title.told().is_empty() || !now.same_address(known) {
            now.title = Words::new(Line::cleaned(&it.title).as_str());
        }
    }
    page.url = String::new();
    page.popup.iter_mut().for_each(|popup| popup.url = told(&popup.url));
    if now != *known {
        its.pages.insert(it.tab, now);
    }
    let mut open = Open { link, number: it.number, handed, floor, folded, last_changes, seen, page };
    open.record(it.number, doc_state);
    its.open.insert(it.tab, open);
}

/// What each browser tab shows, for whoever looks.
pub fn in_tabs(see: &See<'_>, rows: &mut Table<TabId, TabRow>) {
    for (tab, page) in see.model[TabHost].pages.iter() {
        let Some(row) = rows.0.get_mut(tab) else { continue };
        row.title = see.line(&Words::new(page.title()));
        row.opened_by = page.opened_by.filter(|agent| activity::is_shown(see, *agent));
        row.opened_by_plugin = page.opened_by_plugin.clone();
        row.shows = TabShows::Browser(shown(see, *tab, page, row.session));
    }
}
fn shown(see: &See<'_>, tab: TabId, page: &Page, session: SessionId) -> BrowserTab {
    let open = see.model[TabHost].open.get(&tab).map(|open| open.page.clone());
    let mut shown = open.unwrap_or_else(unloaded);
    shown.url = page.address.told().into();
    if shown.agent.is_some_and(|agent| !activity::is_shown(see, agent)) {
        (shown.agent, shown.doing) = (None, None);
    }
    if !hears_of_files(see, session) {
        shown.downloads.iter_mut().flatten().for_each(|download| download.path = None);
    }
    // (the name of a file can look like something else that a path may be)
    let files = if let Some(PageAsks::Upload(it)) = &mut shown.asks { std::mem::take(&mut it.files) } else { vec![] };
    let mut shown = see.all(shown);
    if let Some(PageAsks::Upload(it)) = &mut shown.asks {
        it.files = files.iter().map(|file| file_for(see, file)).collect();
    }
    shown
}
/// A path of the window's, for this reader: whoever isn't here gets its handle, or else its name.
pub fn file_for(see: &See<'_>, file: &FileArg) -> FileArg {
    if !see.is_elsewhere() || matches!(file.kind(), FileKind::Handle { .. }) {
        return file.clone();
    }
    let name = || {
        let name = file.as_str().trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        // (one that begins with `@` would be a handle)
        FileArg::new(name).or_else(|_| FileArg::new(format!("./{name}"))).unwrap_or_else(|_| FileArg::new(".").expect("a path"))
    };
    Place::new(file.as_str()).ok().and_then(|place| see.file_of(&place)).unwrap_or_else(name)
}
fn unloaded() -> BrowserTab {
    BrowserTab {
        url: String::new(),
        loading: false,
        page: PageState::Unloaded,
        private_page: false,
        per_cent_zoom: 100,
        error: None,
        can_go_back: None,
        can_go_forward: None,
        downloads: None,
        agent: None,
        doing: None,
        taken_over: None,
        asks: None,
        popup: None,
        popups_blocked: None,
        find: None,
        devtools: None,
        recording: None,
    }
}
/// Where a download is saved, the user hears at this machine, and whoever is in the same session.
fn hears_of_files(see: &See<'_>, session: SessionId) -> bool {
    let sessions = &see.model[Sessions];
    let is_in = |agent: AgentId, tab: TabId| sessions.tab(tab).is_ok_and(|tab| tab.agent.as_ref().is_some_and(|its| its.agent == agent));
    match see.who {
        Caller::UserHere {} => true,
        Caller::Agent { agent, .. } if !see.is_elsewhere() => sessions.layout(session).is_ok_and(|layout| layout.panes().any(|pane| layout.strip(pane).any(|tab| is_in(*agent, tab)))),
        _ => false,
    }
}

/// An address that came in an answer, as whoever asked may have it.
pub fn told_to(see: &See<'_>, url: &str) -> String {
    see.words(&Words::new(&told(url)))
}

pub fn check(model: &Model) {
    let its = &model[TabHost];
    for (tab, page) in its.pages.iter() {
        assert_eq!(told(page.address.told()), page.address.told(), "the address of {tab} isn't as anybody may be told it");
        assert!(model[Sessions].tab(*tab).map_or(true, |row| row.kind == Kind::Browser), "{tab} has a page, and isn't for one");
    }
    assert!(its.open.iter().all(|(_, open)| Some(open.link) == model.engine.window()), "a page is open in a window that is gone");
    for (tab, open) in its.open.iter() {
        assert!(its.pages.get(tab).is_some() && open.page.url.is_empty(), "a page is open in no tab");
        assert!(open.seen.len() <= SEEN_MAX, "too many remembered reports for {tab}");
        assert_eq!(open.seen.last_key_value().map(|(n, _)| *n), Some(open.number), "latest report missing for {tab}");
        assert_eq!(open.loaded().is_some(), Open::is_loaded(&open.page), "loaded state disagrees for {tab}");
        assert!(open.floor.is_none_or(|(f, _)| open.seen.first_key_value().is_some_and(|(first, _)| f < *first)), "floor out of order for {tab}");
    }
}

// ---- addresses

/// What somebody typed, as an address. One without a scheme gets `https`, and one of this machine or its own network `http`, since hardly
/// any server there has a certificate. A single word is none: it could be something to search for, and Deckhand doesn't search.
pub fn typed(text: &str) -> Result<WebAddress, Refusal> {
    let none = || Refusal::new(ErrorCode::BadArguments, "This isn't a web address, and Deckhand doesn't search for words.");
    let text = text.trim();
    if text.contains(|c: char| c.is_whitespace() || unseen(c)) {
        return Err(none());
    }
    let whole = match text.split_once("://") {
        _ if text.eq_ignore_ascii_case(BLANK) => BLANK.into(),
        Some((scheme, rest)) if scheme.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') => match scheme.to_ascii_lowercase().as_str() {
            // (a browser passes over more slashes, and would find a host where none is seen here)
            "http" | "https" if !rest[..host_end(rest)].rsplit('@').next().unwrap_or_default().is_empty() => text.into(),
            "file" if !rest.is_empty() => text.into(),
            "http" | "https" | "file" => return Err(none()),
            _ => return Err(not_opened()),
        },
        _ => format!("{}://{text}", scheme_for(text).ok_or_else(none)?),
    };
    WebAddress::new(&whole).map_err(|_| none())
}
pub fn not_opened() -> Refusal {
    Refusal::new(ErrorCode::PageNotAllowed, "Deckhand opens only pages with http, https or file.")
}
/// For a host with nothing before it, and maybe a port and a path behind it. Nothing: it isn't one. (`127.0.0.1@evil.example` is at
/// evil.example, so a name before a host is refused with the rest.)
fn scheme_for(text: &str) -> Option<&'static str> {
    let end = text.find(['/', '?', '#']).unwrap_or(text.len());
    let with_port = text[..end].to_lowercase();
    let (host, port) = match with_port.rfind(':') {
        Some(at) if !with_port.ends_with(']') => (&with_port[..at], Some(&with_port[at + 1..])),
        _ => (&with_port[..], None),
    };
    if port.is_some_and(|port| !(1..=5).contains(&port.len()) || !port.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    if let Some(inner) = host.strip_prefix('[') {
        let address: Ipv6Addr = inner.strip_suffix(']')?.parse().ok()?;
        return Some(if address.is_loopback() || address.is_unique_local() || address.is_unicast_link_local() { "http" } else { "https" });
    }
    if let Ok(address) = host.parse::<Ipv4Addr>() {
        // (100.64.0.0/10 are the machines of a private network that spans several places)
        let is_shared = address.octets()[0] == 100 && (64..128).contains(&address.octets()[1]);
        return Some(if address.is_loopback() || address.is_private() || address.is_link_local() || is_shared { "http" } else { "https" });
    }
    if host == "localhost" || host.ends_with(".localhost") {
        return Some("http");
    }
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || !c.is_ascii();
    if let Some((before, last)) = host.rsplit_once('.') {
        let is_name = last.chars().count() >= 2 && !last.contains(|c: char| c.is_ascii_digit()) && !before.starts_with('.') && !before.is_empty();
        return (is_name && host.chars().all(|c| plain(c) || c == '.')).then_some("https");
    }
    // One word is a machine in the same network, if a port or a path says that it is one. (`why?` is a question.)
    let is_machine = host.is_ascii() && host.chars().all(plain) && !host.starts_with('-') && !host.ends_with('-') && (1..=63).contains(&host.len());
    (is_machine && (port.is_some() || text[end..].starts_with('/'))).then_some("http")
}
/// An address as anybody may be told it, and as it is stored: without a name and a password, and without what can't be seen. Its query stays,
/// or the page couldn't come back. One that is too long comes down to whose it is.
pub fn told(url: &str) -> String {
    let cleaned: String = url.chars().filter(|c| !unseen(*c)).collect();
    let url = nameless(cleaned.trim_matches(is_leading));
    let fits = |url: &String| url.len() <= URL_BYTES_MAX;
    if fits(&url) { url } else { Some(origin(&url)).filter(fits).unwrap_or_else(|| BLANK.into()) }
}
/// Whose page it is: two of one origin may read each other. All files are one.
pub fn origin(url: &str) -> String {
    let url = url.trim_start_matches(is_leading);
    let whose = match parts(url) {
        Some((blob, scheme, rest)) => [if blob { "blob:" } else { "" }, scheme, "//", &rest[..host_end(rest)]].concat(),
        None => url[..url.find(':').map_or(url.len(), |at| at + 1)].into(),
    };
    whose.to_lowercase()
}
fn nameless(url: &str) -> String {
    parts(url).map_or_else(|| url.into(), |(blob, scheme, rest)| [if blob { "blob:" } else { "" }, scheme, "//", rest].concat())
}
fn is_leading(c: char) -> bool {
    c.is_ascii_whitespace() || unseen(c)
}
/// What stands before the slashes (`https:`), and all from the host on, without a name before it. For a page on the web a browser takes
/// any number of slashes there, also none, and `\` for one: whatever it takes for a host is one here, too.
fn parts(url: &str) -> Option<(bool, &str, &str)> {
    let url = url.trim_start_matches(is_leading);
    let has = |text: &str, scheme: &str| text.get(..scheme.len()).is_some_and(|it| it.eq_ignore_ascii_case(scheme));
    let (blob, url) = if has(url, "blob:") { (true, url["blob:".len()..].trim_start_matches(is_leading)) } else { (false, url) };
    let web = ["http:", "https:", "ws:", "wss:", "ftp:"].into_iter().find(|scheme| has(url, scheme));
    let (scheme, rest) = url.split_at(web.map(str::len).or_else(|| Some(url.find("://")? + 1))?);
    let to_host = |rest: &str| rest.len() - rest.trim_start_matches(['/', '\\']).len();
    let mut rest = &rest[if web.is_some() { to_host(rest) } else { 2 }..];
    // (behind a name there can be more slashes, and then another one)
    while let Some(name) = rest[..host_end(rest)].rfind('@') {
        rest = &rest[name + 1..];
        rest = &rest[if web.is_some() { to_host(rest) } else { 0 }..];
    }
    Some((blob, scheme, rest))
}
/// Where a host ends that something begins with, with the port behind it.
fn host_end(rest: &str) -> usize {
    rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len())
}
pub fn is_file(url: &str) -> bool {
    let url = url.trim_start_matches(is_leading);
    url.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"))
}
