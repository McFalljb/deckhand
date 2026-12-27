//! Where each client is, where Back leads, and what is seen by that: as each of them is shown it.

use std::time::Duration;

use deckhand_protocol::{
    command::{
        Command,
        desk::{
            AtlasShow, DetailPage, LeftTab, PaneContent, PaneFocus, PaneSplit, PaneZoom, PinProject, PinSession, Pinnable, SessionFocus, SessionHide, SessionMarkAllRead, SessionMarkUnread,
            SessionNextNeedingYou, SessionPin, SessionShowNone, SidebarSection, SidebarView, SortBy, TabFocus, TabMove, ViewExpandRow, ViewFilter, ViewFocus, ViewFold, ViewLayout, ViewLeftTab,
            ViewPageDetail, ViewPanel, ViewPanelCollapse, ViewSidebar, ViewSort,
        },
    },
    message::{ClientMessage, CoreMessage, EventsSubscribe, Facts, Happened},
    policy::{Level, Reach},
    text::FileArg,
    view::{DeskView, NavigationView, Views},
};

use serde_json::{Value, json};

use super::*;
use crate::{
    engine::testing::{for_agent, for_script, may},
    model::place::Place,
};
use Heard::{Done, Refused};

/// The user at their window, with Atlas's session, which has tab 9, and three others: 1 with tabs 1 to 3, 2 with 4, and 3 with 5.
struct User {
    desk: Desk,
    window: Someone,
    all: [SessionId; 3],
    atlas: SessionId,
}
const ALL: [ViewName; 5] = [ViewName::Desk, ViewName::Tabs, ViewName::Sessions, ViewName::Navigation, ViewName::Projects];
impl User {
    fn new() -> Self {
        let mut desk = Desk::new();
        let mut made = None;
        desk.does(|cx| {
            let atlas = begin(cx, true);
            opens_one(cx, atlas, 9, a_tab(atlas, Kind::Shell, true), Front::Keys);
            made = Some((atlas, [opens(cx, 1..=3), opens(cx, [4]), opens(cx, [5])]));
        });
        let (atlas, all) = made.unwrap();
        let window = desk.window();
        let mut user = Self { desk, window, all, atlas };
        user.opens_the_window();
        user.says(focus(all[0]));
        user
    }
    fn browser(&mut self) -> Someone {
        let mut browser = self.desk.browser();
        self.desk.watch(&mut browser, &ALL);
        browser
    }
    fn hears(&mut self, command: impl Into<Command>) -> Heard {
        self.desk.asks(&mut self.window, command);
        self.desk.answer(&mut self.window)
    }
    #[track_caller]
    fn says(&mut self, command: impl Into<Command>) {
        assert_eq!(self.hears(command), Done);
    }
    #[track_caller]
    fn does(&mut self, who: &mut Someone, command: impl Into<Command>) {
        self.desk.asks(who, command);
        assert_eq!(self.desk.answer(who), Done);
    }
    /// Which session this one shows (0: Atlas's, `None`: the Deck), where Back leads, and which page is beside it.
    fn at(&mut self, who: &mut Someone) -> At {
        let desk = shown_to(&mut self.desk, who).desk.unwrap();
        self.place(&desk)
    }
    fn here(&mut self) -> At {
        let desk = self.shows().desk.unwrap();
        self.place(&desk)
    }
    fn place(&self, desk: &DeskView) -> At {
        let of = |session: Option<SessionId>| session.map(|it| if it == self.atlas { 0 } else { 1 + self.all.iter().position(|other| *other == it).unwrap() });
        assert_eq!(desk.atlas_open, desk.session == Some(self.atlas));
        (of(desk.session), of(desk.back_to), desk.left_tab)
    }
    /// What the window is shown.
    fn shows(&mut self) -> Views {
        shown_to(&mut self.desk, &mut self.window)
    }
    /// There is one window, so a new one takes the place of the one before.
    fn opens_the_window(&mut self) {
        self.window = self.desk.window();
        self.desk.watch(&mut self.window, &ALL);
    }
    /// `None`: the window.
    fn is_in_front(&mut self, who: Option<&Someone>, focused: bool, hidden: bool) {
        let facts = ClientMessage::Facts(Facts { focused, hidden, usage_visible: None, light: None, scale: None, fps: None });
        self.desk.says(who.unwrap_or(&self.window), &facts);
    }
    fn unseen(&self) -> Vec<u64> {
        self.desk.model()[Sessions].unseen.iter().map(|(tab, ())| tab.local.get()).collect()
    }
    fn marks_all(&mut self) {
        self.desk.does(|cx| {
            let all: Vec<_> = cx.model[Sessions].tabs.iter().map(|(tab, _)| *tab).collect();
            all.into_iter().for_each(|tab| _ = cx.model[Sessions].unseen.insert(tab, ()));
            shown::settle(cx);
        });
    }
    fn navigation(&mut self) -> NavigationView {
        self.shows().navigation.unwrap()
    }
}
fn shown_to(desk: &mut Desk, who: &mut Someone) -> Views {
    assert_eq!(desk.hears(who), []);
    who.views.views().clone()
}
type At = (Option<usize>, Option<usize>, LeftTab);
use LeftTab::{Files, Sessions as Page};
fn focus(session: SessionId) -> SessionFocus {
    SessionFocus { session }
}
fn atlas(open: bool) -> AtlasShow {
    AtlasShow { open }
}
fn page(tab: LeftTab) -> ViewLeftTab {
    ViewLeftTab { tab, keep_layout: None }
}

// ---- where each is

/// Whatever one client does, the others are where they were, with their keyboard: the window here as well.
#[test]
fn each_client_goes_where_it_wants_and_moves_no_other() {
    let mut user = User::new();
    let [_, two, three] = user.all;
    let mut phone = user.browser();
    assert_eq!(user.at(&mut phone), (Some(1), None, Page), "it begins where the window is");
    user.says(focus(two));
    assert_eq!((user.here(), user.at(&mut phone)), ((Some(2), None, Page), (Some(1), None, Page)));
    let keyboard = user.desk.model()[Sessions].sight(two, Viewer::Window).unwrap();
    for command in [Command::from(atlas(true)), atlas(false).into(), focus(three).into(), TabFocus { tab: tab(4) }.into(), page(LeftTab::Docks).into(), SessionShowNone {}.into()] {
        let text = format!("{command:?}");
        user.does(&mut phone, command);
        assert_eq!((user.here(), user.shows().desk.unwrap().tab), ((Some(2), None, Page), Some(tab(4))), "{text}");
        assert_eq!(user.desk.model()[Sessions].sight(two, Viewer::Window).unwrap(), keyboard);
    }
    // (another page of it is somebody else, and begins as the window is by then)
    let mut other = user.browser();
    assert_eq!((user.at(&mut other), user.at(&mut phone)), ((Some(2), None, Page), (None, Some(2), Page)));

    // It finds its own place again as long as it can come back, and afterwards that of the window.
    user.desk.is_needed();
    for (late, should) in [(false, (None, Some(2), Page)), (true, (Some(2), None, Page))] {
        user.desk.leaves(&phone);
        user.desk.later(if late { crate::limits::CLIENT_WAIT + Duration::from_secs(1) } else { Duration::from_secs(60) });
        user.desk.comes_back(&mut phone);
        user.desk.watch(&mut phone, &ALL);
        assert_eq!(user.at(&mut phone), should);
    }
}

/// Both mean the window. An agent that handles the user's workspace can bring a session or Atlas before them, as in v1. It can't take those away
/// again, nor their keyboard within a session, and one that does only its own work brings nothing.
#[test]
fn a_script_and_an_agent_bring_only_the_window_somewhere() {
    let mut user = User::new();
    let [one, two, _] = user.all;
    let (mut script, mut phone) = (user.desk.program(for_script()), user.browser());
    user.does(&mut script, focus(two));
    assert_eq!((user.here(), user.at(&mut phone)), ((Some(2), None, Page), (Some(1), None, Page)));
    user.desk.does(|cx| may(cx, 1, Level::Free, Some(Reach::AllLocal)));
    let (mut agent, mut other) = (user.desk.program(for_agent(1)), user.desk.agent(2, Level::Free));
    let says = |user: &mut User, who: &mut Someone, command: Command| tells(user, who, command);
    assert!(matches!(says(&mut user, &mut other, focus(one).into()), Refused(_)));
    assert_eq!((says(&mut user, &mut agent, focus(one).into()), user.here()), (Done, (Some(1), None, Page)));
    assert_eq!(says(&mut user, &mut agent, SessionShowNone {}.into()), Refused(ErrorCode::UserOnly));
    assert_eq!((says(&mut user, &mut agent, atlas(true).into()), user.here()), (Done, (Some(0), Some(1), Page)));
    assert_eq!(says(&mut user, &mut agent, atlas(false).into()), Refused(ErrorCode::UserOnly));
    assert_eq!((says(&mut user, &mut agent, focus(two).into()), user.here()), (Done, (Some(0), Some(2), Page)), "it waits behind Atlas");
    let tab = TabFocus { tab: tab(1) };
    assert_eq!((says(&mut user, &mut agent, tab.into()), user.here()), (Refused(ErrorCode::UserOnly), (Some(0), Some(2), Page)));
    assert_eq!(user.at(&mut phone), (Some(1), None, Page));
    assert_eq!(user.hears(focus(SessionId::here(99))), Refused(ErrorCode::NotFound));
}

/// Whoever goes to a tab or a pane of another session is in that session, with the keyboard in that pane.
#[test]
fn a_tab_or_a_pane_brings_its_session() {
    let mut user = User::new();
    user.says(PaneSplit { direction: Direction::Right, content: PaneContent::Move(tab(3)), pane: None, focus: None });
    let there = pane_of(&user.desk, 1);
    for command in [Command::from(PaneFocus { pane: Some(there), step: None }), TabFocus { tab: tab(3) }.into()] {
        user.says(focus(user.all[1]));
        assert_eq!((user.here().0, user.shows().desk.unwrap().tab), (Some(2), Some(tab(4))));
        let should = if matches!(command, Command::TabFocus(_)) { tab(3) } else { tab(2) };
        user.says(command);
        assert_eq!((user.here().0, user.shows().desk.unwrap().tab), (Some(1), Some(should)));
    }
}

/// Also if it was where the window is when its link broke: that one has gone on since.
#[test]
fn a_client_that_was_where_the_window_is_finds_that_again() {
    let mut user = User::new();
    let two = user.all[1];
    let mut phone = user.browser();
    let width = |user: &mut User, phone: &mut Someone| shown_to(&mut user.desk, phone).navigation.unwrap().left_width;
    user.desk.is_needed();
    let its_own = ((Some(1), None, Page), 300);
    for (late, should) in [(Duration::from_secs(60), its_own), (crate::limits::CLIENT_WAIT + Duration::from_secs(1), ((Some(2), None, Page), 222))] {
        assert_eq!((user.at(&mut phone), width(&mut user, &mut phone)), its_own);
        user.desk.leaves(&phone);
        user.says(focus(two));
        user.says(layout(Some(222), None));
        user.desk.later(late);
        user.desk.comes_back(&mut phone);
        user.desk.watch(&mut phone, &ALL);
        assert_eq!((user.at(&mut phone), width(&mut user, &mut phone)), should, "after {late:?}");
        user.says(focus(user.all[0]));
        user.says(layout(Some(300), None));
    }
}

/// A session has its tabs beside its files. Whichever of the two somebody turns to, the keyboard is there, and so is whatever goes by it.
#[test]
fn the_keyboard_is_on_the_side_that_they_see() {
    let mut user = User::new();
    let [one, two, _] = user.all;
    user.desk.does(|cx| [6, 7].into_iter().for_each(|id| opens_one(cx, one, id, a_tab(one, Kind::Doc, false), Front::Shown)));
    let keys = |user: &mut User| {
        let views = user.shows();
        let tab = views.desk.unwrap().tab.unwrap();
        assert_eq!(views.sessions.unwrap().0[&one].active, Some(tab));
        assert!(shown::in_view(user.desk.model(), Viewer::Window).unwrap().1.contains(&tab), "{tab} isn't what they see");
        (user.here().2, tab.local.get())
    };
    assert_eq!(keys(&mut user), (Page, 3));
    user.says(page(Files));
    assert_eq!(keys(&mut user), (Files, 7));
    user.says(SessionMarkUnread { session: one, unread: true, tab: None });
    assert_eq!(user.unseen(), [7]);
    // (a page that is only beside them leaves them where they are)
    user.says(page(LeftTab::Tools));
    assert_eq!(keys(&mut user), (LeftTab::Tools, 7));
    user.says(page(Page));
    assert_eq!(keys(&mut user), (Page, 3));
    user.says(page(Files));
    user.says(focus(one));
    assert_eq!(keys(&mut user), (Page, 3), "a session that they choose is shown with its tabs");
    // To Atlas and back, to another one, and with the next core.
    user.says(page(Files));
    user.says(page(LeftTab::Tools));
    user.says(atlas(true));
    user.says(atlas(false));
    assert_eq!(keys(&mut user), (Files, 7), "Files -> Tools -> Atlas -> Back keeps Files");
    user.desk.restart(Ends::Killed);
    user.opens_the_window();
    assert_eq!(keys(&mut user), (Files, 7));
    let mut script = user.desk.program(for_script());
    user.does(&mut script, focus(two));
    user.does(&mut script, focus(one));
    assert_eq!(keys(&mut user), (Files, 7));
    // A file that goes to the other side takes them along, if they have it before them.
    let pane = pane_of(&user.desk, 3);
    user.says(TabMove { tab: tab(7), pane, index: None });
    assert_eq!(keys(&mut user), (Page, 7));
}

/// `session.focused` is about this machine's window, once for each change.
#[test]
fn others_hear_where_the_window_goes_and_not_a_browser() {
    let mut user = User::new();
    let [one, two, three] = user.all;
    let (mut phone, mut listens) = (user.browser(), user.desk.program(for_script()));
    user.desk.says(&listens, &ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }));
    user.desk.hears(&mut listens);
    user.does(&mut phone, focus(three));
    user.says(focus(two));
    user.says(focus(two));
    user.says(focus(one));
    let said = user.desk.hears(&mut listens).into_iter().filter_map(|it| if let CoreMessage::Event(event) = it { Some(event.what) } else { None });
    let went: Vec<_> = said.filter_map(|it| if let Happened::SessionFocused(it) = it { Some(it.session) } else { None }).collect();
    assert_eq!(went, [two, one]);
}

// ---- Atlas, and back

#[test]
fn back_from_atlas_leads_to_the_same_session_and_the_same_side_of_it() {
    let mut user = User::new();
    let [one, two, _] = user.all;
    for beside in [Page, Files] {
        user.says(page(beside));
        user.says(atlas(true));
        assert_eq!(user.here().0, Some(0));
        user.says(atlas(true));
        assert_eq!(user.here().1, Some(1), "to open it once more changes nothing");
        user.says(atlas(false));
        assert_eq!(user.here(), (Some(1), None, beside));
        user.says(atlas(false));
        assert_eq!(user.here(), (Some(1), None, beside), "nobody is at Atlas");
    }
    // By a session that they choose they are there, and nothing leads back.
    user.says(atlas(true));
    user.says(focus(two));
    assert_eq!(user.here(), (Some(2), None, Page));
    // A page that covers all covers Atlas, too.
    user.says(atlas(true));
    user.says(page(LeftTab::Docks));
    assert_eq!(user.here(), (Some(2), None, LeftTab::Docks));
    user.says(focus(two));
    assert_eq!(user.here(), (Some(2), None, Page), "and a session that they choose is shown, also if it was behind that");
    // From the Deck back to the Deck.
    user.says(focus(one));
    user.says(SessionShowNone {});
    assert_eq!(user.here(), (None, Some(1), Page));
    user.says(atlas(true));
    user.says(atlas(false));
    assert_eq!(user.here().0, None);
}

/// Whatever comes to the front by itself while they are at Atlas waits behind it.
#[test]
fn nobody_else_takes_them_away_from_atlas() {
    let mut user = User::new();
    let [one, two, three] = user.all;
    let mut script = user.desk.program(for_script());
    user.says(page(Files));
    user.says(atlas(true));
    user.does(&mut script, focus(one));
    assert_eq!(user.here().1, Some(1));
    user.does(&mut script, focus(two));
    assert_eq!(user.here(), (Some(0), Some(2), Page));
    user.does(&mut script, TabFocus { tab: tab(5) });
    assert_eq!((user.here().0, user.here().1), (Some(0), Some(3)));
    // It is gone by the time that they go back.
    closes(&mut user, three, 5);
    assert_eq!((user.here().0, user.here().1), (Some(0), None));
    user.says(atlas(false));
    assert_eq!(user.here(), (None, None, Page));
}
fn tells(user: &mut User, who: &mut Someone, command: impl Into<Command>) -> Heard {
    user.desk.asks(who, command);
    user.desk.answer(who)
}
const USER_ONLY: Heard = Refused(ErrorCode::UserOnly);
#[test]
fn nobody_else_covers_atlas() {
    let mut user = User::new();
    let mut script = user.desk.program(for_script());
    user.says(atlas(true));
    assert_eq!((tells(&mut user, &mut script, page(LeftTab::Docks)), user.here()), (USER_ONLY, (Some(0), Some(1), Page)));
    assert_eq!((tells(&mut user, &mut script, page(LeftTab::Jobs)), user.here()), (USER_ONLY, (Some(0), Some(1), Page)));
    assert_eq!((tells(&mut user, &mut script, page(LeftTab::Tools)), user.here()), (Done, (Some(0), Some(1), LeftTab::Tools)), "this is only beside it");
}
/// Neither off one of the column's nor off one that has the keyboard. (To bring one that covers all before a session anybody may.)
#[test]
fn nobody_else_takes_them_off_a_page_that_covers_all() {
    let mut user = User::new();
    let mut script = user.desk.program(for_script());
    for command in [to("sidebar_filter").into(), Command::from(page(Page)), page(Files).into(), page(LeftTab::Plugins).into()] {
        let text = format!("{command:?}");
        user.says(page(Page));
        user.does(&mut script, page(LeftTab::Docks));
        assert_eq!((tells(&mut user, &mut script, command), user.here()), (USER_ONLY, (Some(1), None, LeftTab::Docks)), "{text}");
    }
    user.does(&mut script, to("files_filter"));
    assert_eq!(user.here(), (Some(1), None, LeftTab::Docks), "it is there as well");
    user.says(page(Page));
    user.says(to("settings_page"));
    for widget in ["", "files_filter", "sidebar_filter"] {
        assert_eq!((tells(&mut user, &mut script, to(widget)), user.navigation().focus), (USER_ONLY, Some(Line::cleaned("settings_page"))), "{widget}");
    }
    user.says(to("sidebar_filter"));
    user.does(&mut script, to(""));
}

#[test]
fn atlass_prompt_isnt_there_without_atlas() {
    let mut user = User::new();
    assert_eq!((user.hears(to("agent_input")), user.navigation().focus), (Refused(ErrorCode::NotNow), None));
}
/// Whichever way they leave Atlas, its prompt has the keyboard no more, and nobody is kept from what they may do otherwise.
#[test]
fn whoever_leaves_atlas_leaves_its_prompt() {
    let mut user = User::new();
    let two = user.all[1];
    let mut script = user.desk.program(for_script());
    for leaves in [Command::from(atlas(false)), focus(two).into(), SessionShowNone {}.into(), page(LeftTab::Docks).into(), TabFocus { tab: tab(4) }.into()] {
        let text = format!("{leaves:?}");
        user.says(atlas(true));
        user.says(to("agent_input"));
        user.says(page(LeftTab::Tools));
        assert_eq!(user.navigation().focus, Some(Line::cleaned("agent_input")), "a page beside it takes nobody away");
        user.says(leaves);
        assert_eq!(user.navigation().focus, None, "{text}");
        user.does(&mut script, to("files_filter"));
        user.says(to("palette"));
        user.says(atlas(true));
        user.says(atlas(false));
        assert_eq!(user.navigation().focus, Some(Line::cleaned("palette")), "what is nothing of Atlas's stays");
        user.says(to(""));
    }
    // Atlas's own pages (e.g. atlas:inbox) also clear on departure, including closing them when Atlas's session wasn't open.
    user.says(focus(user.all[0]));
    user.is_in_front(None, true, false);
    user.says(atlas(true));
    user.says(to("atlas:inbox"));
    user.says(atlas(false));
    assert_eq!(user.navigation().focus, None);
    user.does(&mut script, to("files_filter"));
    user.marks_all();
    user.says(to("atlas:inbox"));
    assert!(shown::in_view(user.desk.model(), Viewer::Window).is_none());
    user.says(atlas(false));
    assert_eq!(user.navigation().focus, None);
    assert!(!user.unseen().contains(&3), "leaving atlas:inbox uncovers the session behind it");
}

#[test]
fn opening_the_first_file_on_files_keeps_them_on_files() {
    let mut user = User::new();
    let one = user.all[0];
    let mut phone = user.browser();
    user.says(page(Files));
    user.does(&mut phone, page(Files));
    user.desk.does(|cx| opens_one(cx, one, 20, a_tab(one, Kind::Changes, false), Front::Shown));
    assert_eq!(user.here().2, Files);
    assert_eq!(user.at(&mut phone).2, Files);
    assert_eq!(user.shows().desk.unwrap().tab, Some(tab(20)));
}

fn closes(user: &mut User, session: SessionId, only: u64) {
    user.desk.does(|cx| change(cx, session, Change::Close(Closes { tabs: vec![tab(only)], session: Some(session), comments: None, after: cx.unit() })).unwrap());
}

/// (That another agent's comes only if there is no other: `agents::marks`.)
#[test]
fn whoever_was_in_a_session_that_closes_comes_to_the_one_opened_last() {
    let mut user = User::new();
    let [one, two, three] = user.all;
    let mut empty = None;
    user.desk.does(|cx| empty = Some(begin(cx, false)));
    let mut phone = user.browser();
    user.says(focus(two));
    user.does(&mut phone, focus(three));
    closes(&mut user, two, 4);
    assert_eq!((user.here().0, user.at(&mut phone).0), (Some(3), Some(3)), "neither the empty one nor Atlas's");
    closes(&mut user, three, 5);
    assert_eq!((user.here().0, user.at(&mut phone).0), (Some(1), Some(1)));
    user.desk.does(|cx| change(cx, one, Change::Close(Closes { tabs: vec![tab(1), tab(2), tab(3)], session: Some(one), comments: None, after: cx.unit() })).unwrap());
    assert_eq!((user.here().0, user.at(&mut phone).0), (None, None), "the Deck");
}

/// The window comes back to where it was, and how it was arranged. What it looked for isn't stored.
#[test]
fn a_new_core_has_the_window_where_it_was() {
    let mut user = User::new();
    let again = |user: &mut User| {
        user.desk.restart(Ends::Killed);
        user.opens_the_window();
        user.here()
    };
    user.says(page(Files));
    user.says(ViewLayout { left_width: Some(222), left_open: None, right_open: None, right_width: None, drawer_width: None, drawer_pinned: None });
    user.says(ViewFilter { text: Some(Line::cleaned("x")), running: None, waiting: None, pinned: None, show_hidden: None });
    assert_eq!(again(&mut user), (Some(1), None, Files));
    let navigation = user.navigation();
    assert_eq!((navigation.left_width, navigation.filter), (222, None));
    user.says(atlas(true));
    assert_eq!(again(&mut user), (Some(0), Some(1), Page));
    user.says(atlas(false));
    assert_eq!(user.here(), (Some(1), None, Files));
    // From the Deck it comes to the session that was there before, as v1.
    user.says(SessionShowNone {});
    assert_eq!(again(&mut user), (Some(1), None, Files));
}

fn stored(user: &User, table: &str) -> Value {
    serde_json::from_str(&user.desk.there.0.borrow().store[&(table.to_string(), "null".to_string())]).unwrap()
}
fn stores(user: &User, table: &str, row: &Value) {
    user.desk.there.0.borrow_mut().store.insert((table.into(), "null".into()), row.to_string());
}

/// An older core can't show what a newer one wrote there. It begins anew, and that stays for the newer one, whatever goes on here, until the
/// user goes somewhere themselves, or arranges something.
#[test]
fn what_a_newer_core_wrote_of_the_window_goes_only_when_the_user_decides_anew() {
    let mut user = User::new();
    let [one, two, three] = user.all;
    user.says(layout(Some(222), None));
    user.says(ViewSort { section: SidebarSection::Projects, by: SortBy::Name });
    let (mut place, mut arranged) = (stored(&user, "window_place"), stored(&user, "window_arranged"));
    place["page"] = json!("hologram");
    arranged["sort"]["projects"] = json!("moon");
    stores(&user, "window_place", &place);
    stores(&user, "window_arranged", &arranged);
    let are_there = |user: &User| [stored(user, "window_place") == place, stored(user, "window_arranged") == arranged];
    for _ in 0..2 {
        user.desk.restart(Ends::Killed);
        user.opens_the_window();
        assert_eq!((user.here(), user.navigation().left_width), ((None, None, Page), 300));
        let mut script = user.desk.program(for_script());
        user.does(&mut script, focus(two));
        user.does(&mut script, layout(Some(250), None));
        assert_eq!((user.here(), user.navigation().left_width), ((Some(2), None, Page), 250));
        let mut phone = user.browser();
        assert_eq!(user.at(&mut phone), (Some(2), None, Page));
        user.does(&mut phone, focus(three));
        user.does(&mut phone, layout(Some(270), None));
        assert_eq!(are_there(&user), [true, true]);
    }
    user.says(focus(one));
    assert_eq!((are_there(&user), user.here()), ([false, true], (Some(1), None, Page)));
    user.says(layout(Some(280), None));
    assert_eq!((are_there(&user), user.navigation().left_width), ([false, false], 280));
    user.desk.restart(Ends::Killed);
    user.opens_the_window();
    assert_eq!((user.here(), user.navigation().left_width), ((Some(1), None, Page), 280));
}

/// Whatever is stored of the window's place, a core starts, and `check` finds it right.
#[test]
fn a_place_that_cant_be_is_put_right() {
    let mut user = User::new();
    let ([one, two, _], atlas) = (user.all, user.atlas);
    let visits = |all: &[SessionId]| all.iter().map(|it| json!([it, 1_700_000_000_000_u64])).collect::<Vec<_>>();
    let cases = [
        // (as `stored/window_place.jsonl` has it: there the second is Atlas's, and here it isn't)
        ("back from no Atlas", json!({ "session": two, "back": { "session": one, "files": true }, "page": "sessions", "visits": visits(&[one, two]) }), (Some(2), None, Page)),
        ("back to Atlas", json!({ "session": atlas, "back": { "session": atlas }, "visits": visits(&[atlas]) }), (Some(0), None, Page)),
        ("from the Deck to Atlas", json!({ "back": { "session": atlas }, "visits": visits(&[atlas]) }), (None, None, Page)),
        ("another was last", json!({ "session": one, "visits": visits(&[one, two]) }), (Some(1), None, Page)),
        ("it never was there", json!({ "session": one, "page": "files" }), (Some(1), None, Files)),
        ("it is gone", json!({ "session": SessionId::here(99), "back": { "session": one }, "visits": visits(&[two, SessionId::here(99)]) }), (Some(1), None, Page)),
        ("right", json!({ "session": atlas, "back": { "session": one, "files": true }, "visits": visits(&[one, atlas]) }), (Some(0), Some(1), Page)),
    ];
    for (what, row, should) in cases {
        stores(&user, "window_place", &row);
        user.desk.restart(Ends::Killed);
        user.opens_the_window();
        assert_eq!(user.here(), should, "{what}");
        let now = stored(&user, "window_place");
        user.desk.restart(Ends::Killed);
        assert_eq!(stored(&user, "window_place"), now, "{what}: once more");
    }
}

/// #635: switching, Atlas, the Deck and the column are done in the very unit, and ask nothing of a disk or of git.
#[test]
fn nobody_waits_for_a_disk_to_go_somewhere() {
    let mut user = User::new();
    let [_, two, _] = user.all;
    let steps = [
        Command::from(focus(two)),
        atlas(true).into(),
        atlas(false).into(),
        SessionShowNone {}.into(),
        page(Files).into(),
        page(LeftTab::Docks).into(),
        ViewSidebar { view: SidebarView::Attention }.into(),
        ViewFilter { text: Some(Line::cleaned("a")), running: None, waiting: None, pinned: None, show_hidden: None }.into(),
        ViewSort { section: SidebarSection::Projects, by: SortBy::Attention }.into(),
    ];
    for command in steps {
        let text = format!("{command:?}");
        user.says(command);
        assert_eq!(user.desk.there.0.borrow().jobs.len(), 0, "{text}");
    }
}

// ---- seen

/// Each tab that is before somebody who is there: with the keyboard or without, and none that another pane or a page covers. What was marked
/// as unread is seen by that, and nothing else is.
#[test]
fn seen_is_what_somebody_in_front_has_before_them() {
    let mut user = User::new();
    let everything = vec![1, 2, 3, 4, 5, 9];
    let split = |with, pane| PaneSplit { direction: Direction::Right, content: PaneContent::Move(tab(with)), pane, focus: None };
    user.says(split(3, None));
    // Now 1 and 2 are in one pane, which shows 2, and 3 is in another, with the keyboard.
    let hidden = pane_of(&user.desk, 3);
    let sees = |user: &mut User, who: Option<&Someone>| {
        user.is_in_front(who, false, false);
        user.marks_all();
        user.is_in_front(who, true, false);
        let unseen = user.unseen();
        user.is_in_front(who, false, false);
        everything.iter().copied().filter(|tab| !unseen.contains(tab)).collect::<Vec<_>>()
    };
    user.marks_all();
    assert_eq!(user.unseen(), everything, "nobody is in front");
    user.is_in_front(None, true, true);
    assert_eq!(user.unseen(), everything, "nor is a window that is hidden");
    assert_eq!(sees(&mut user, None), [2, 3]);
    user.says(PaneZoom { pane: Some(hidden), zoom: Some(true) });
    assert_eq!(sees(&mut user, None), [3]);
    // (what it covers is seen as soon as it doesn't any more. 3, marked while it was before them, stays so)
    user.is_in_front(None, true, false);
    user.marks_all();
    user.says(PaneZoom { pane: Some(hidden), zoom: Some(false) });
    assert_eq!(user.unseen(), [1, 3, 4, 5, 9]);
    user.says(page(LeftTab::Docks));
    assert_eq!(sees(&mut user, None), Vec::<u64>::new());
    user.says(page(Files));
    assert_eq!(sees(&mut user, None), [2, 3], "beside a session without files it is there all the same");
    user.says(SessionShowNone {});
    assert_eq!(sees(&mut user, None), Vec::<u64>::new());
    user.says(atlas(true));
    assert_eq!(sees(&mut user, None), [9]);
    // A browser that is in front sees what it shows, wherever the window is.
    let mut phone = user.browser();
    let two = user.all[1];
    user.does(&mut phone, focus(two));
    assert_eq!(sees(&mut user, Some(&phone)), [4]);
    // Its link breaks: nobody is there any more.
    user.is_in_front(Some(&phone), true, false);
    user.desk.leaves(&phone);
    user.marks_all();
    assert_eq!(user.unseen(), everything);
}

/// From Atlas they come to a page that covers all, and Back's session is behind that: nobody has seen it on the way.
#[test]
fn what_a_page_covers_from_the_first_isnt_seen() {
    let mut user = User::new();
    user.is_in_front(None, true, false);
    for covers in [LeftTab::Docks, LeftTab::Inventory, LeftTab::Jobs, LeftTab::AllJobs, LeftTab::Plugins, LeftTab::Services] {
        user.says(atlas(true));
        user.marks_all();
        user.says(page(covers));
        assert_eq!((user.here(), user.unseen()), ((Some(1), None, covers), vec![1, 2, 3, 4, 5, 9]));
        user.says(page(Page));
        assert_eq!(user.unseen(), [1, 2, 4, 5, 9]);
    }
}

/// Settings and the like take the room of all tabs, too, though they are no page of the column. A field or a sheet doesn't.
#[test]
fn a_page_with_the_keyboard_covers_what_is_behind_it() {
    let mut user = User::new();
    user.is_in_front(None, true, false);
    let pages = ["settings", "settings_page", "settings:machines", "fleet", "usage", "jobs:new", "services", "atlas:inbox"];
    let others = ["palette", "sidebar_filter", "browser_url", "job_sheet", "atlas:chat"];
    for (widget, covers) in pages.map(|it| (it, true)).into_iter().chain(others.map(|it| (it, false))) {
        user.marks_all();
        user.says(to(widget));
        assert_eq!(shown::in_view(user.desk.model(), Viewer::Window).is_none(), covers, "{widget}");
        // (what was before them all the time, and is marked there, stays so)
        user.marks_all();
        user.says(to(""));
        assert_eq!(!user.unseen().contains(&3), covers, "{widget}");
    }
}

/// A tab that comes before them is seen, whichever way it comes. One that they mark as unread there stays so until they come to it anew.
#[test]
fn what_comes_before_them_is_seen_and_what_they_mark_there_stays() {
    let mut user = User::new();
    let [one, two, _] = user.all;
    let unread = |session, tab, unread| SessionMarkUnread { session, unread, tab };
    user.is_in_front(None, true, false);
    user.marks_all();
    user.says(TabFocus { tab: tab(1) });
    assert_eq!(user.unseen(), [2, 3, 4, 5, 9]);
    user.says(focus(two));
    assert_eq!(user.unseen(), [2, 3, 5, 9]);
    user.says(unread(two, None, true));
    assert_eq!(user.unseen(), [2, 3, 4, 5, 9], "without a tab it is the one in front");
    user.says(focus(two));
    assert_eq!(user.unseen(), [2, 3, 5, 9]);
    user.says(unread(one, Some(tab(1)), true));
    assert_eq!(user.unseen(), [1, 2, 3, 5, 9]);
    user.says(unread(one, Some(tab(2)), false));
    assert_eq!(user.unseen(), [1, 3, 5, 9]);
    user.says(unread(one, None, false));
    assert_eq!(user.unseen(), [5, 9], "without a tab it is all of the session");
    assert_eq!(user.hears(unread(one, Some(tab(4)), true)), Refused(ErrorCode::NotFound));
}

/// The tabs that the user has opened beside Atlas's own count as those of any session, for the next one that needs them and for the bell's
/// *Mark all*. Its own conversation doesn't, since the drawer says how that is. Nobody else is led there.
#[test]
fn atlass_other_tabs_need_the_user_as_any_do() {
    let mut user = User::new();
    let atlas = user.atlas;
    user.desk.does(|cx| opens_one(cx, atlas, 10, a_tab(atlas, Kind::Shell, false), Front::Behind));
    let next = |user: &mut User, who: Option<&mut Someone>| {
        let who = who.unwrap_or(&mut user.window);
        user.desk.asks(who, SessionNextNeedingYou { back: None });
        let reply = user.desk.reply::<SessionNextNeedingYou>(who);
        (reply.session, reply.tab)
    };
    let unread = |tab| SessionMarkUnread { session: atlas, unread: true, tab: Some(tab) };
    user.says(unread(tab(9)));
    assert_eq!(next(&mut user, None), (None, None));
    user.says(unread(tab(10)));
    let mut script = user.desk.program(for_script());
    assert_eq!((next(&mut user, Some(&mut script)), user.here().0), ((None, None), Some(1)));
    assert_eq!((next(&mut user, None), user.here().0), ((Some(atlas), Some(tab(10))), Some(0)));

    user.marks_all();
    user.desk.asks(&mut script, SessionMarkAllRead {});
    assert_eq!((user.desk.answer(&mut script), user.unseen()), (Refused(ErrorCode::UserOnly), vec![1, 2, 3, 4, 5, 9, 10]));
    user.desk.asks(&mut user.window, SessionMarkAllRead {});
    assert_eq!((user.desk.reply::<SessionMarkAllRead>(&mut user.window).count.get(), user.unseen()), (4, vec![]));
}

/// Only Atlas's own conversation is left out. Its other pages stay there as well, and need the user all the same.
#[test]
fn a_page_that_stays_at_atlas_needs_the_user_too() {
    let mut user = User::new();
    let atlas = user.atlas;
    user.desk.does(|cx| opens_one(cx, atlas, 10, a_tab(atlas, Kind::Atlas, true), Front::Behind));
    for (marked, needs) in [(9, None), (10, Some(tab(10)))] {
        user.says(SessionMarkUnread { session: atlas, unread: true, tab: Some(tab(marked)) });
        user.desk.asks(&mut user.window, SessionNextNeedingYou { back: None });
        assert_eq!(user.desk.reply::<SessionNextNeedingYou>(&mut user.window).tab, needs);
    }
}

// ---- how each has arranged their window

fn to(widget: &str) -> ViewFocus {
    ViewFocus { widget: Line::cleaned(widget) }
}

fn layout(left_width: Option<u32>, right_open: Option<bool>) -> ViewLayout {
    ViewLayout { left_width, right_open, left_open: None, right_width: None, drawer_width: None, drawer_pinned: None }
}
#[test]
fn each_arranges_their_own_window() {
    let mut user = User::new();
    let mut phone = user.browser();
    let before = shown_to(&mut user.desk, &mut phone).navigation.unwrap();
    assert_eq!((before.left_width, before.right_width, before.drawer_width, before.left_open, before.right_open), (300, 320, 420, true, true));
    for (asked, is) in [(1, 200), (333, 333), (9999, 480)] {
        user.says(layout(Some(asked), None));
        assert_eq!(user.navigation().left_width, is);
    }
    // (a page comes with its column, unless they say that this stays as it is)
    for (keep_layout, open) in [(Some(true), false), (None, true)] {
        user.says(ViewLayout { left_open: Some(false), ..layout(None, None) });
        user.says(ViewLeftTab { tab: LeftTab::Tools, keep_layout });
        assert_eq!((user.here().2, user.navigation().left_open), (LeftTab::Tools, open));
    }
    let (usage, todos) = (Line::cleaned("usage"), Line::cleaned("todos"));
    user.says(layout(None, Some(false)));
    user.says(ViewPanel { panel: usage.clone(), open: false });
    assert!(!user.navigation().right_open);
    let all = [
        Command::from(ViewPanel { panel: usage.clone(), open: true }),
        ViewPanel { panel: todos.clone(), open: true }.into(),
        ViewPanel { panel: usage.clone(), open: true }.into(),
        ViewPanelCollapse { panel: todos.clone(), collapsed: true }.into(),
        ViewSidebar { view: SidebarView::Attention }.into(),
        ViewFold { section: SidebarSection::Chats, folded: true }.into(),
        ViewFold { section: SidebarSection::Open, folded: true }.into(),
        ViewFold { section: SidebarSection::Open, folded: false }.into(),
        ViewSort { section: SidebarSection::Projects, by: SortBy::Name }.into(),
        ViewExpandRow { path: FileArg::new("/w/site").unwrap(), expanded: true }.into(),
        ViewPageDetail { page: DetailPage::Plugins, plugin: Some("tidy".parse().unwrap()), service: None }.into(),
        ViewFilter { text: Some(Line::cleaned("web")), running: Some(true), waiting: None, pinned: None, show_hidden: None }.into(),
        ViewFilter { text: None, running: None, waiting: None, pinned: Some(true), show_hidden: None }.into(),
        ViewFocus { widget: Line::cleaned("palette") }.into(),
    ];
    all.into_iter().for_each(|command| user.says(command));
    let now = user.navigation();
    assert!(now.right_open, "a panel that opens has its column open");
    assert_eq!((now.panels, now.collapsed_panels, now.sidebar, now.folded), (Some(vec![usage.clone(), todos.clone()]), Some(vec![todos.clone()]), SidebarView::Attention, vec![SidebarSection::Chats]));
    assert_eq!((now.sort[&SidebarSection::Projects], now.expanded, now.page), (SortBy::Name, Some(vec![FileArg::new("/w/site").unwrap()]), Some(DetailPage::Plugins)));
    assert_eq!(now.filter, Some(deckhand_protocol::view::SidebarFilter { text: Line::cleaned("web"), running: true, waiting: false, pinned: true, show_hidden: false }), "each part by itself");
    assert_eq!((now.focus, now.plugin), (Some(Line::cleaned("palette")), Some("tidy".parse().unwrap())));
    user.says(ViewPageDetail { page: DetailPage::Plugins, plugin: None, service: None });
    let cleared = user.navigation();
    assert_eq!((cleared.page, cleared.plugin, cleared.service), (None, None, None), "without either there is no detail");
    assert_eq!(shown_to(&mut user.desk, &mut phone).navigation.unwrap(), before);
    assert_eq!(user.hears(ViewPanel { panel: Line::cleaned(""), open: true }), Refused(ErrorCode::BadArguments));
    user.says(ViewPanel { panel: usage, open: false });
    assert_eq!(user.navigation().panels, Some(vec![todos]));
    // Neither a list nor what they look for grows without an end: the oldest one goes.
    let nth = |n: u32| Line::cleaned(&format!("p{n}"));
    (0..70).for_each(|n| user.says(ViewPanelCollapse { panel: nth(n), collapsed: true }));
    assert_eq!(user.navigation().collapsed_panels, Some((6..70).map(nth).collect()));
    user.says(ViewFilter { text: Some(Line::cleaned(&"x".repeat(500))), running: None, waiting: None, pinned: None, show_hidden: None });
    assert_eq!(user.navigation().filter.unwrap().text.as_str().len(), 200);
}

/// Only the user's own hand opens what takes their keys. A script may turn to what only shows something, and its field is there then.
#[test]
fn a_script_opens_nothing_that_takes_the_users_keys() {
    let mut user = User::new();
    let mut script = user.desk.program(for_script());
    for (widget, may) in [("palette", false), ("settings", false), ("setup", false), ("rename_session", false), ("sidebar_filter", true), ("files_filter", true), ("", true)] {
        user.says(ViewLayout { left_open: Some(false), ..layout(None, None) });
        user.desk.asks(&mut script, to(widget));
        assert_eq!(user.desk.answer(&mut script) == Done, may, "{widget}");
        assert_eq!(user.navigation().left_open, widget.ends_with("filter"), "{widget}");
        if widget == "files_filter" {
            assert_eq!(user.here().2, Files);
        }
    }
    user.says(atlas(true));
    user.says(to("agent_input"));
    user.desk.asks(&mut script, to("files_filter"));
    assert_eq!(user.desk.answer(&mut script), Refused(ErrorCode::UserOnly), "whoever writes to Atlas goes on doing so");
}

// ---- pinned, and hidden

#[test]
fn what_is_pinned_is_in_its_order_and_what_is_hidden_is_marked() {
    let mut user = User::new();
    let [site, docs] = workspace::testing::projects(&mut user.desk, ["/w/site", "/w/docs"]);
    user.opens_the_window();
    let project = |project| Pinnable::Project(PinProject { project });
    let session = |session| Pinnable::Session(PinSession { session });
    let pins = |what, pinned, index| SessionPin { what, pinned, index };
    let projects = |user: &mut User| {
        let views = user.shows();
        let all = &views.projects.as_ref().unwrap().0;
        let sessions = &views.sessions.as_ref().unwrap().0;
        let order = views.navigation.as_ref().unwrap().projects.clone().unwrap();
        ([site, docs].map(|it| all[&it].pinned), user.all.map(|it| (sessions[&it].pinned, sessions[&it].hidden)), order)
    };
    user.says(pins(project(site), true, None));
    user.says(pins(project(docs), true, None));
    assert_eq!((projects(&mut user).0, projects(&mut user).2), ([Some(0), Some(1)], vec![site, docs]));
    user.says(pins(project(docs), true, Some(0)));
    assert_eq!((projects(&mut user).0, projects(&mut user).2), ([Some(1), Some(0)], vec![docs, site]));
    user.says(pins(project(docs), true, None));
    assert_eq!(projects(&mut user).0, [Some(1), Some(0)], "it is there already, and stays where it is");
    user.says(pins(project(docs), false, None));
    assert_eq!(projects(&mut user).0, [Some(0), None]);
    user.says(SessionHide { what: project(docs), hidden: true });
    assert_eq!(projects(&mut user).2, [site]);
    user.says(ViewFilter { text: None, running: None, waiting: None, pinned: None, show_hidden: Some(true) });
    assert_eq!(projects(&mut user).2, [site, docs]);
    user.says(SessionHide { what: project(docs), hidden: false });

    let [one, two, three] = user.all;
    user.says(pins(session(three), true, None));
    user.says(pins(session(one), true, Some(9)));
    user.says(SessionHide { what: session(two), hidden: true });
    assert_eq!(projects(&mut user).1, [(Some(1), false), (None, true), (Some(0), false)]);
    // They last, and go with the session.
    user.desk.restart(Ends::Killed);
    let sessions = |user: &User| {
        let model = user.desk.model();
        [one, two, three].map(|it| (sidebar::pinned(model, it), sidebar::is_hidden(model, it)))
    };
    assert_eq!(sessions(&user), [(Some(1), false), (None, true), (Some(0), false)]);
    closes(&mut user, three, 5);
    assert_eq!(sessions(&user)[0], (Some(0), false));
    user.window = user.desk.window();
    assert_eq!(user.hears(pins(session(three), true, None)), Refused(ErrorCode::NotFound));
    assert_eq!(user.hears(pins(project(ProjectId::here(99)), true, None)), Refused(ErrorCode::NotFound));
    user.says(SessionHide { what: session(two), hidden: false });
    assert_eq!(sessions(&user)[1], (None, false));
}

/// A folder that somebody opened by itself is a workspace, and no session on the list. (Each stands there once it has anything else.)
#[test]
fn the_column_has_every_session_but_atlass_and_a_mere_folders() {
    let mut user = User::new();
    let [one, two, three] = user.all;
    let mut folder = None;
    user.desk.does(|cx| {
        let it = begin(cx, false);
        opens_one(cx, it, 7, a_tab(it, Kind::Doc, false), Front::Shown);
        works_in(cx, it, OpenIn { folder: Place::new("/w/loose").unwrap(), project: None, alone: true });
        folder = Some(it);
    });
    user.says(focus(two));
    let open = |user: &mut User| user.navigation().open.unwrap();
    assert_eq!(open(&mut user), [two, one, three], "where they are, then where they were");
    user.desk.does(|cx| opens_one(cx, folder.unwrap(), 8, a_tab(folder.unwrap(), Kind::Shell, false), Front::Shown));
    assert_eq!(open(&mut user).len(), 4);
    let navigation = user.navigation();
    assert_eq!((navigation.attention.unwrap().len(), navigation.waiting_filtered), (4, None));
}

#[test]
fn follows_repairs_a_keyboard_left_on_empty_main_even_on_the_sessions_page() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let session = desk.tries(|cx| Ok(begin(cx, false))).unwrap();
    desk.asks(&mut window, focus(session));
    assert_eq!(desk.answer(&mut window), Heard::Done);
    desk.does(|cx| {
        opens_one(cx, session, 1, a_tab(session, Kind::Doc, false), Front::Behind);
        // Simulate a background insertion that left the viewer's keyboard in its original pane.
        let row = cx.model[Sessions].sessions.change(&session).unwrap();
        row.shown.reverse();
        shown::follows(cx, session, false);
        assert_eq!(cx.model[Sessions].sight(session, Viewer::Window).unwrap().in_front(), Some(TabId::here(1)));
    });
}
