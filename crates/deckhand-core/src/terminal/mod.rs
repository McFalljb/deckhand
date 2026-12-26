//! Terminal emulators and the core's side of the holder's children.
//!
//! **For the domains above,** beside `News`:
//!
//! - `shows`: which child a tab shows, whenever that changes. Whoever looks at the tab is told, and moves on with it.
//! - `size_for`: what a new terminal starts with. If the command said that its pane isn't laid out yet, wait for `News::Panes`.
//! - `room_for`: how much room all panes together have, chosen the same way.
//! - `stands`, `types`: only for `harness::composer`, which types for somebody.
//!
//! **For the child behind a terminal** (`child`, which comes next): `begins` with an emulator, and once more if that is made anew;
//! `prints` for every slice of its output, `shows_new` after so many of them, and `ends`. How the holder stands with its input is
//! dealt with here already.

mod look;
mod marks;
mod picture;
mod size;
mod tail;
mod typing;
mod viewers;
mod vt;

use deckhand_holder_wire::{
    ChildKey, Instance, Moment,
    attach::Attached,
    launch::{Kind, Size},
    message::{Code, ToCore, ToHolder},
    record::{ChildRecord, Process, Step},
};
use deckhand_protocol::{
    activity::Exit,
    caller::Caller,
    id::{PaneId, TabId},
    message::{Facts, Panes},
    settings::SettingName,
    text::Wall,
};

use picture::{For, Later};
use size::LaidOut;
pub use size::{StartsWith, room_for, size_for};
use tail::Tail;
use typing::Typing;
pub use typing::{Stands, stands, types};
use viewers::{At, Shown, Viewer};
pub use viewers::{attach, detach, flows, goes_on, said_on, scrolls_down};
use vt::{Read, Vt};

use crate::{
    engine::{
        Cx, LinkId,
        command::stubs,
        io::{Effect, ProcessId},
        links,
    },
    model::{self, Domain, Model, rows::state},
    settings,
};

state! {
    pub struct Terminals {
        /// The holder that there is a link to.
        holder: Live<(), Instance>,
        children: Live<ChildKey, Child>,
        /// What `types` has sent, until it `counts`.
        typed: Live<ChildKey, String>,
        /// Which child each tab shows.
        shown: Live<TabId, Shown>,
        viewers: Live<At, Viewer>,
        /// These links have no room for more of their terminals now.
        full: Live<LinkId, ()>,
        /// How a client has laid its panes out.
        panes: Live<LinkId, LaidOut>,
        /// What any terminal was given last.
        last_size: Live<(), Size>,
        /// No picture is made before that, and none for these before their own time.
        pictures_from: Live<(), Moment>,
        /// Only news changes these.
        screens: Loose<ChildKey, Screen>,
        no_picture: Loose<(ChildKey, For), Later>,
    }
}
/// A child's terminal: what it shows, what it printed last for whoever looks, and what is typed for it.
pub(super) struct Screen {
    vt: Vt,
    tail: Tail,
    typing: Typing,
    decides: Option<size::Decides>,
    /// Its program was told so, if it asked.
    has_keyboard: bool,
    /// How often the terminal couldn't answer, since the program doesn't read.
    unanswered: u64,
}
impl Screen {
    /// What the terminal itself says to its program.
    fn answers(&mut self, bytes: &[u8]) {
        self.unanswered += u64::from(!self.typing.puts(bytes));
    }
}
#[derive(Debug, Clone)]
pub enum News {
    /// There is a link to this holder, and these are all the children that it has.
    Attached { holder: Instance, children: Vec<(ChildKey, Kind, Fate)> },
    /// The link is gone. The children may live on.
    HolderGone,
    /// It can be told something large again.
    HolderHasRoom,
    /// How the start of a child stands.
    Started { child: ChildKey, fate: Fate },
    /// The holder doesn't do something that it was asked for this child.
    Refused { child: ChildKey, code: Code },
    /// Its program has ended, and so has its output. Without an `exit` nobody knows how.
    Exited { child: ChildKey, exit: Option<Exit> },
    /// The user has typed something there: a key, and not what the terminal says of the mouse or of the keyboard.
    ///
    /// `sent_off`: it ended with Enter. The holder has that once it has accepted so many bytes (`Stands::accepted`).
    Typed { child: ChildKey, by: Caller, sent_off: Option<u64> },
    /// The holder has said how much it has of what was typed for this child: `stands`.
    Accepted(ChildKey),
    /// This client has said how large its panes are: `size_for`.
    Panes(LinkId),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// Nobody knows yet whether it runs.
    Starting,
    Ran(ProcessId),
    /// It ran, and `Exited` follows.
    Ended(ProcessId),
    /// It is certain that it never ran. `errno`: the system's reason.
    Failed {
        step: Step,
        errno: i32,
    },
}
impl Domain for Terminals {
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        match news {
            model::News::Links(links::News::Went(link)) => viewers::went(cx, *link),
            model::News::Settings(settings::News::Set(SettingName::KeepSessions)) if cx.model.terminal.holder().is_some() => says_whether_to_keep(cx),
            _ => {}
        }
    }
    fn check(model: &Model) {
        let it = &model.terminal;
        for screen in it.screens.values() {
            screen.tail.check();
            screen.typing.check();
        }
        it.check_viewers();
    }
}
/// Says that it is `terminal` that speaks to the holder: nobody else can make one.
pub struct Sole(());
#[cfg(test)]
impl Sole {
    pub(crate) fn of_a_test() -> Self {
        Self(())
    }
}

// ---- the session holder. What a child prints is W2-E's to add.

/// Whether the children go on once this core is gone. The holder hears it when the store has it, and first of all on each link:
/// what it was told on another one may be from before.
fn says_whether_to_keep(cx: &mut Cx<'_>) {
    let sessions = cx.model.settings.keeps_sessions();
    cx.tell_holder(Sole(()), &ToHolder::Keep { sessions }, Effect::Writes).expect("it always fits");
}

pub fn attached(cx: &mut Cx<'_>, it: Attached) {
    cx.model.terminal.holder.insert((), it.instance);
    says_whether_to_keep(cx);
    let children = it.children.iter().map(|(key, kind, record)| (*key, *kind, fate(record))).collect();
    cx.tell(News::Attached { holder: it.instance, children });
    for (key, _, record) in &it.children {
        size::stands(cx, *key, record.size);
        input_stands(cx, *key, record);
        tell_end(cx, *key, record);
    }
}
pub fn holder_gone(cx: &mut Cx<'_>) {
    cx.model.terminal.holder.remove(&());
    let all: Vec<_> = cx.model.terminal.screens.keys().copied().collect();
    all.into_iter().for_each(|child| stops_listening(cx, child));
    cx.tell(News::HolderGone);
}
pub fn holder_has_room(cx: &mut Cx<'_>) {
    let all: Vec<_> = cx.model.terminal.screens.keys().copied().collect();
    all.into_iter().for_each(|child| typing::send(cx, child));
    cx.tell(News::HolderHasRoom);
}
pub fn holder_said(cx: &mut Cx<'_>, said: ToCore<'_>) {
    match said {
        ToCore::Child { key, record, .. } => {
            cx.tell(News::Started { child: key, fate: fate(&record) });
            input_stands(cx, key, &record);
            tell_end(cx, key, &record);
        }
        ToCore::Refused { key: Some(key), code: Code::InputFull | Code::Gap, .. } => {
            stops_listening(cx, key);
        }
        // (also of one that it was asked something else about: whoever waits for its start knows)
        ToCore::Refused { key: Some(key), code, .. } => cx.tell(News::Refused { child: key, code }),
        _ => {}
    }
}
fn stops_listening(cx: &mut Cx<'_>, child: ChildKey) {
    typing::counts(cx, child);
    if let Some(screen) = cx.model.terminal.screens.get_mut(&child) {
        screen.typing.waits_for_its_word();
    }
}
fn input_stands(cx: &mut Cx<'_>, child: ChildKey, record: &ChildRecord) {
    typing::counts(cx, child);
    if let Some(screen) = cx.model.terminal.screens.get_mut(&child) {
        screen.typing.stands(record.input, has_ended(record));
        typing::send(cx, child);
        cx.tell(News::Accepted(child));
    }
}
fn has_ended(record: &ChildRecord) -> bool {
    matches!(record.process, Process::Ended { .. } | Process::Failed { .. })
}
fn fate(record: &ChildRecord) -> Fate {
    match record.process {
        Process::Starting => Fate::Starting,
        Process::Failed { step, errno } => Fate::Failed { step, errno },
        Process::Running | Process::Ended { .. } => {
            let program = record.program.expect("one that ran has its process: `ChildRecord::check`");
            let fate = if record.process == Process::Running { Fate::Ran } else { Fate::Ended };
            fate(ProcessId { pid: program.pid.unsigned_abs(), started: program.born })
        }
    }
}
/// (All that it printed comes first: that is W2-E's.)
fn tell_end(cx: &mut Cx<'_>, child: ChildKey, record: &ChildRecord) {
    if let Process::Ended { code, signal, .. } = record.process {
        let exit = code.map(Exit::Code).or(signal.map(Exit::Signal));
        cx.tell(News::Exited { child, exit });
    }
}

/// The tab shows this child's terminal from now on, or none any more. `only_here`: nobody types there or decides its size but in
/// this machine's own window, as in a setup, which installs programs here and asks for passwords.
pub fn shows(cx: &mut Cx<'_>, tab: TabId, child: Option<ChildKey>, only_here: bool) {
    // (a request can do this, and still be refused. So whoever looks is told in the next turn: `goes_on`)
    match child {
        Some(child) => _ = cx.model.terminal.shown.insert(tab, Shown { child, only_here }),
        None => _ = cx.model.terminal.shown.remove(&tab),
    }
}
/// How a client has laid its panes out. It says all of it each time.
pub fn panes(cx: &mut Cx<'_>, link: LinkId, it: Panes) {
    cx.model.terminal.panes.insert(link, LaidOut::of(it));
    cx.tell(News::Panes(link));
}
/// What only a client knows of itself.
pub fn facts(cx: &mut Cx<'_>, _: LinkId, it: Facts) {
    // (a terminal has the same colours for all who look. So one of them says what the system is: this machine's own window)
    if let Some(light) = it.light.filter(|_| *cx.caller == Caller::UserHere {}) {
        settings::system_is(cx, light);
    }
}

// ---- for the child behind a terminal

/// Its terminal is here, and has read its output up to `offset`. `record`: as the holder has it. `starts`: of one that is only
/// starting now, what `size_for` said.
///
/// **If it has one already, this takes its place:** whoever looks gets a picture of it. What was typed stays, and how much of it
/// was taken, and who decides over the size.
#[cfg_attr(not(test), expect(dead_code, reason = "`child` starts terminals with it"))]
pub(super) fn begins(cx: &mut Cx<'_>, child: ChildKey, vt: Vt, offset: u64, record: &ChildRecord, starts: Option<StartsWith>) {
    if let Some(screen) = cx.model.terminal.screens.get_mut(&child) {
        (screen.vt, screen.tail) = (vt, Tail::new(offset));
        screen.typing.is_shown_anew();
        viewers::is_shown_anew(cx, child);
        return input_stands(cx, child, record);
    }
    let shown_by = starts.and_then(|it| it.shown_by);
    if shown_by.is_some() {
        size::was_given(&mut cx.model.terminal, vt.size());
    }
    let who = shown_by.and_then(|link| cx.model.engine.links().find(|(id, _)| **id == link)).and_then(|(_, link)| link.caller.clone());
    let decides = who.map(|who| size::Decides { who, at: None });
    let typing = Typing::new(record.input, has_ended(record));
    cx.model.terminal.screens.insert(child, Screen { vt, tail: Tail::new(offset), typing, decides, has_keyboard: false, unanswered: 0 });
}
/// The next slice of its output. Who looks isn't shown it yet.
#[cfg_attr(not(test), expect(dead_code, reason = "`child` reads output with it"))]
pub(super) fn prints(cx: &mut Cx<'_>, child: ChildKey, bytes: &[u8], read: Read, now: Wall) {
    let Some(screen) = cx.model.terminal.screens.get_mut(&child) else { return };
    let heard = screen.vt.feed(bytes, read, now);
    screen.tail.printed(bytes);
    screen.answers(&heard.answers);
    typing::send(cx, child);
}
/// Everybody who looks is shown what it printed. No unit ends before that.
#[cfg_attr(not(test), expect(dead_code, reason = "`child` calls it after so many slices"))]
pub(super) fn shows_new(cx: &mut Cx<'_>, child: ChildKey) {
    viewers::show(cx, child);
}
/// There is nothing of it any more. That is the last that is said of it: no tab shows it, and whoever looked is told.
#[cfg_attr(not(test), expect(dead_code, reason = "`child` lets terminals go with it"))]
pub(super) fn ends(cx: &mut Cx<'_>, child: ChildKey) {
    viewers::ends(cx, child);
    cx.model.terminal.screens.remove(&child);
    cx.model.terminal.typed.remove(&child);
    cx.model.terminal.no_picture.retain(|(of, _), _| *of != child);
}

#[derive(Debug, Clone, PartialEq)]
pub struct Child {
    /// What runs in front of the shell.
    program: Option<String>,
    stopping: bool,
}

impl Terminals {
    /// The holder that there is a link to.
    pub fn holder(&self) -> Option<Instance> {
        self.holder.get(&()).copied()
    }
    /// When `goes_on` has something to do.
    pub fn work_at(&self) -> Option<Moment> {
        self.next_work()
    }
    /// Whether this client has said how large it shows the pane.
    pub fn shows_pane(&self, link: LinkId, pane: PaneId) -> bool {
        self.panes.get(&link).is_some_and(|it| it.sizes.contains_key(&pane))
    }
    pub fn running(&self, child: ChildKey) -> Option<&str> {
        self.children.get(&child)?.program.as_deref()
    }
    #[cfg(test)]
    pub(crate) fn put(&mut self, child: ChildKey, program: &str) {
        self.children.insert(child, Child { program: Some(program.into()), stopping: false });
    }
    #[cfg(test)]
    pub(crate) fn is_stopping(&self, child: ChildKey) -> bool {
        self.children.get(&child).is_some_and(|child| child.stopping)
    }
}

/// Ends it. `Exited` follows.
pub fn stop(cx: &mut Cx<'_>, child: ChildKey) {
    if let Some(child) = cx.model.terminal.children.change(&child) {
        child.stopping = true;
    }
}

stubs! {
    desk: HolderReplace HolderRecover HolderRestart;
}

#[cfg(test)]
pub(crate) fn exited(cx: &mut Cx<'_>, child: ChildKey, exit: Exit) {
    cx.model.terminal.children.remove(&child);
    cx.tell(News::Exited { child, exit: Some(exit) });
}
/// For tests of whoever types. (Once `child` is here, terminals come by themselves, and `begins_for` and `prints_for` go.)
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub(crate) fn begins_for(cx: &mut Cx<'_>, child: ChildKey, record: &ChildRecord) {
        let size = Size { columns: 80, rows: 24, width: 0, height: 0 };
        begins(cx, child, Vt::new(size, &look::Look::of("deckhand", false)).unwrap(), 0, record, None);
        input_stands(cx, child, record);
    }
    pub(crate) fn prints_for(cx: &mut Cx<'_>, child: ChildKey, bytes: &str) {
        prints(cx, child, bytes.as_bytes(), Read::First, Wall::at(1));
        shows_new(cx, child);
    }
    /// So many bytes were ever typed for it, by all that this core knows.
    pub(crate) fn end_of_input(model: &Model, child: ChildKey) -> Option<u64> {
        let of = &model.terminal;
        Some(of.screens.get(&child)?.typing.end() + of.typed.get(&child).map_or(0, |text| text.len() as u64))
    }
    /// Somebody who looks at it types. (How that comes over a link, `viewers` has its own tests for.)
    pub(crate) fn user_types(cx: &mut Cx<'_>, child: ChildKey, bytes: &str) {
        typing::counts(cx, child);
        let typing = &mut cx.model.terminal.screens.get_mut(&child).expect("somebody looks at it").typing;
        let run = "a user";
        if !typing.knows(run) {
            typing.comes(run.into());
        }
        let (offset, _) = typing.stands_for(run);
        assert_eq!(typing.typed(run, offset, bytes.as_bytes(), true), typing::Typed::Took(bytes.len()));
        let sent_off = typing::is_sent_off(bytes.as_bytes()).then(|| typing.end());
        cx.tell(News::Typed { child, by: Caller::UserHere {}, sent_off });
        typing::send(cx, child);
    }
}
/// What happens at each limit of these: `engine::proofs::limits`.
#[cfg(test)]
pub(crate) mod full {
    pub(crate) use super::{
        picture::tests::a_picture_has_its_limit,
        typing::tests::{
            a_program_that_doesnt_read_gets_no_paste_with_a_hole_in_it, of_too_many_typists_the_one_that_has_been_away_for_longest_is_forgotten,
            the_holder_is_told_no_more_than_the_program_is_about_to_read,
        },
        viewers::tests::{
            a_picture_takes_the_place_of_too_much_that_waits, a_picture_that_cant_be_made_is_tried_again, only_so_many_bytes_are_on_their_way, whoever_comes_back_in_time_goes_on_where_it_was,
        },
    };
}
