//! Who looks at a terminal, and what each of them is sent: first a picture, or nothing if it still has enough, and then the
//! bytes that the program prints, each size in its place among them. The core's emulator and a viewer's get the same, so they
//! show the same.
//!
//! **A viewer belongs to a tab,** and is told of the terminal that this shows, by `terminal.attached`: on which channel, and
//! which `run` it is. If the tab gets another terminal, so does the viewer, on another channel. Each `terminal.attach` has one
//! answer that names it, and what nobody asked for names the channel that it ends.
//!
//! **What a viewer is owed stands with the viewer** (`Told`), and leaves when its link has room: how much of its typing was
//! taken, a picture, bytes. Only `goes` sends any of it. A link takes little of its terminals (`Cx::flows`), so what waits,
//! waits here, where nothing is lost by dropping it, and a thousand keys are one frame. Its viewers take turns, one piece each,
//! whoever had none for longest first: a flood lets every echo through, and every new terminal.
//!
//! Of a viewer's bytes at most `VIEWER_CREDIT` are on their way; it gives them back once it has read them. Whoever is too far
//! behind gets a picture instead, once it has given everything back: so one that is slow gets one at a time.
//!
//! **Pictures are made one a turn** (`goes_on`), since a large one takes some ms, **and in half of the core's time at most:** after
//! one that took so long there is none for as long again. Bytes go meanwhile.

use std::collections::BTreeSet;

use deckhand_holder_wire::{ChildKey, Moment, launch::Size};
use deckhand_protocol::{
    caller::Caller,
    command::agents::Tone,
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame},
    id::TabId,
    message::{CoreMessage, TerminalAttach, TerminalAttached, TerminalDetach, TerminalGone, TerminalPlace, TerminalTo, Toast},
    number::Count,
    text::Line,
};
use ghostty_sys::encode_focus;

use super::{
    News, Sole, Terminals,
    picture::{self, For, Lacks},
    size,
    tail::{Mark, Next, Place},
    typing::{self, Reads, Typed},
};
use crate::{
    engine::{Cx, LinkId, UnitNo, io::OnChannel},
    limits::{VIEWER_BEHIND_MAX, VIEWER_CREDIT},
};

/// One viewer: a link of a client's, and the channel that it has the terminal on.
pub type At = (LinkId, Channel);

#[derive(Debug, Clone, PartialEq)]
pub struct Viewer {
    tab: TabId,
    pub who: Caller,
    whom: For,
    /// The `terminal.attach` that has no answer yet. After that it is known by its channel.
    asked: Option<Count>,
    /// What it still had when it came.
    have: Option<TerminalPlace>,
    /// The terminal that it was told of. `None`: the tab's is only starting.
    of: Option<Told>,
    /// How large its place for this tab is.
    pub fits: Option<Size>,
    has_keyboard: bool,
    /// Which piece on its link was the last for it: they take turns.
    turn: u64,
}
#[derive(Debug, Clone, PartialEq)]
struct Told {
    child: ChildKey,
    /// What it types is counted under this name: `Typing`.
    run: String,
    /// It was told that something typed there can be taken.
    takes: bool,
    /// So much of its typing was taken, and it wasn't told yet.
    credit: usize,
    /// What it was sent. If it needs a picture, that is of no use any more.
    place: Place,
    /// Bytes that it hasn't given back.
    on_their_way: usize,
    /// It needs a picture, since then.
    needs: Option<UnitNo>,
    /// What its picture lacks. `None`: all, since that is of a screen that isn't there any more.
    lacks: Option<Lacks>,
    /// It may still have the picture before this one, and can't go on with that: until it has read what follows this one, nobody
    /// knows that it got it.
    may_have_older: bool,
}
impl Told {
    /// What its picture lacks, if it can go on with that when it comes back.
    fn picture(&self) -> Option<Lacks> {
        self.lacks.filter(|_| self.needs.is_none() && !self.may_have_older)
    }
}
impl Viewer {
    /// The terminal that it was told of.
    pub fn child(&self) -> Option<ChildKey> {
        Some(self.of.as_ref()?.child)
    }
    pub(super) fn tab(&self) -> TabId {
        self.tab
    }
}
/// What can go to a viewer now.
enum Owed {
    Credit(usize),
    /// Only `goes_on` makes one.
    Picture,
    Next(Next),
}
/// What a tab shows.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shown {
    pub child: ChildKey,
    /// Only this machine's window may see it, type there and decide its size.
    pub only_here: bool,
}

impl Terminals {
    /// Setup can show local paths and password prompts. It is absent for every other caller.
    fn shown_to(&self, tab: TabId, who: &Caller) -> Option<&Shown> {
        self.shown.get(&tab).filter(|shown| !shown.only_here || matches!(who, Caller::UserHere {}))
    }
    pub(super) fn may_touch(&self, viewer: &Viewer) -> bool {
        self.shown_to(viewer.tab, &viewer.who).is_some_and(|shown| Some(shown.child) == viewer.child())
    }
    /// Whether anything is taken that it types.
    fn takes_from(&self, viewer: &Viewer) -> bool {
        self.may_touch(viewer) && viewer.child().and_then(|child| self.screen(child)).is_some_and(|screen| screen.typing.reads() == Reads::Yes)
    }
    fn of(&self, child: ChildKey) -> Vec<At> {
        self.viewers.iter().filter(|(_, it)| it.child() == Some(child)).map(|(at, _)| *at).collect()
    }
    fn told(&mut self, at: At) -> &mut Told {
        self.viewers.change(&at).and_then(|it| it.of.as_mut()).expect("whoever asks has looked")
    }
    /// Whether its tab shows another terminal than the one that it was told of, and it can be told now. Or it may type by now,
    /// and was told that it can't, or may no more.
    fn is_behind_its_tab(&self, viewer: &Viewer) -> bool {
        let is_told = |shown: &Shown| Some(shown.child) == viewer.child() && viewer.of.as_ref().is_some_and(|told| if told.takes { self.may_touch(viewer) } else { !self.takes_from(viewer) });
        self.shown_to(viewer.tab, &viewer.who).is_none_or(|shown| !is_told(shown) && self.screen(shown.child).is_some() && !self.is_coming_back(shown.child))
    }
    /// What there is for it at this moment, if its link has room.
    fn owes(&self, viewer: &Viewer, now: Moment) -> Option<Owed> {
        self.shown_to(viewer.tab, &viewer.who)?;
        let told = viewer.of.as_ref()?;
        let tail = &self.screen(told.child)?.tail;
        if told.credit > 0 {
            return Some(Owed::Credit(told.credit));
        }
        if told.needs.is_none() {
            return tail.next(told.place, VIEWER_CREDIT.saturating_sub(told.on_their_way)).map(Owed::Next);
        }
        (told.on_their_way == 0 && self.picture_at(told.child, viewer.whom) <= now).then_some(Owed::Picture)
    }
    /// When one can be made: when it is its time, and that of any.
    fn picture_at(&self, child: ChildKey, whom: For) -> Moment {
        picture::when(&self.no_picture, child, whom).max(self.pictures_from.get(&()).copied().unwrap_or(Moment(0)))
    }
    /// Those that need one, on links that have room, and when it can be made for each.
    fn need_pictures(&self) -> impl Iterator<Item = (Moment, UnitNo, At)> {
        self.viewers.iter().filter(|((link, _), _)| self.full.get(link).is_none()).filter_map(|(at, viewer)| {
            let told = viewer.of.as_ref().filter(|told| told.on_their_way == 0 && self.screen(told.child).is_some())?;
            Some((self.picture_at(told.child, viewer.whom), told.needs?, *at))
        })
    }
    pub(super) fn next_work(&self) -> Option<Moment> {
        let is_behind = self.viewers.iter().any(|(_, it)| self.is_behind_its_tab(it));
        if is_behind { Some(Moment(0)) } else { self.need_pictures().map(|(when, ..)| when).min() }
    }
}

/// A client shows a terminal from now on.
pub fn attach(cx: &mut Cx<'_>, link: LinkId, it: TerminalAttach) {
    let TerminalAttach { tab, attach, formats, have } = it;
    leaves_tab(cx, link, tab);
    let refusal = if cx.model[Terminals].shown_to(tab, cx.caller).is_none() {
        Refusal::new(ErrorCode::NotFound, format!("There is no terminal in {tab}."))
    } else if let Some(whom) = For::of(cx.caller, &formats) {
        let (at, who) = ((link, cx.new_channel()), cx.caller.clone());
        cx.model[Terminals].viewers.insert(at, Viewer { tab, who, whom, asked: Some(attach), have, of: None, fits: None, has_keyboard: false, turn: 0 });
        return tell(cx, at);
    } else {
        Refusal::new(ErrorCode::Unsupported, "Another machine or a browser has to be able to draw a terminal from text.")
    };
    cx.send(link, CoreMessage::TerminalGone(TerminalGone { tab, to: TerminalTo::Attach(attach), refusal }));
}
pub fn detach(cx: &mut Cx<'_>, link: LinkId, it: TerminalDetach) {
    leaves_tab(cx, link, it.tab);
}
fn leaves_tab(cx: &mut Cx<'_>, link: LinkId, tab: TabId) {
    let before = cx.model[Terminals].viewers.iter().find(|((its, _), it)| *its == link && it.tab == tab).map(|(at, _)| *at);
    if let Some(at) = before
        && let Some(attach) = leaves(cx, at).asked
    {
        let refusal = Refusal::new(ErrorCode::Cancelled, format!("The terminal in {tab} isn't asked for any more."));
        cx.send(link, CoreMessage::TerminalGone(TerminalGone { tab, to: TerminalTo::Attach(attach), refusal }));
    }
}
/// Its link is gone.
pub(super) fn went(cx: &mut Cx<'_>, link: LinkId) {
    let its: Vec<_> = cx.model[Terminals].viewers.iter().filter(|((of, _), _)| *of == link).map(|(at, _)| *at).collect();
    cx.model[Terminals].full.insert(link, ()); // nothing goes there any more
    its.into_iter().for_each(|at| _ = leaves(cx, at));
    cx.model[Terminals].panes.remove(&link);
    cx.model[Terminals].full.remove(&link);
}
/// It looks no more. What it had typed is remembered: it can come back. If the room on its link was held for its picture, the
/// others there have it now.
fn leaves(cx: &mut Cx<'_>, at: At) -> Viewer {
    let terminals = &mut cx.model[Terminals];
    let viewer = terminals.viewers.remove(&at).expect("whoever asks has looked");
    if let Some(told) = &viewer.of {
        let child = told.child;
        if let Some(screen) = terminals.screen_mut(child) {
            screen.typing.leaves(&told.run, told.picture());
            keyboard(cx, child);
        }
    }
    goes(cx, at.0);
    viewer
}
/// It has no terminal any more, and hears why.
fn is_gone(cx: &mut Cx<'_>, at: At) {
    let Viewer { tab, asked, .. } = leaves(cx, at);
    let refusal = Refusal::new(ErrorCode::Gone, format!("The terminal in {tab} is gone."));
    cx.send(at.0, CoreMessage::TerminalGone(TerminalGone { tab, to: asked.map_or(TerminalTo::Channel(at.1), TerminalTo::Attach), refusal }));
}
/// There is nothing of this child any more, so nobody looks at it. In the same turn `goes_on` tells them so, or what their tab shows by
/// now; if that is only starting, they wait for it.
pub(super) fn ends(cx: &mut Cx<'_>, child: ChildKey) {
    for at in cx.model[Terminals].of(child) {
        let viewer = Viewer { of: None, ..leaves(cx, at) };
        cx.model[Terminals].viewers.insert(at, viewer);
    }
}

/// Tells a viewer what its tab shows, if it doesn't know.
fn tell(cx: &mut Cx<'_>, at: At) {
    let terminals = &cx.model[Terminals];
    let Some(viewer) = terminals.viewers.get(&at).filter(|it| terminals.is_behind_its_tab(it)) else { return };
    let Some(child) = terminals.shown_to(viewer.tab, &viewer.who).map(|shown| shown.child) else { return is_gone(cx, at) };
    if viewer.child() == Some(child) {
        begins_anew(cx, at);
        return;
    }
    let (mut viewer, new) = if viewer.asked.is_some() {
        (cx.model[Terminals].viewers.remove(&at).expect("just there"), at)
    } else {
        // (a frame that was for the other terminal can be on its way, so this one has a channel of its own)
        (leaves(cx, at), (at.0, cx.new_channel()))
    };
    let have = viewer.have.take();
    let back = have.as_ref().and_then(|have| cx.model[Terminals].screen_mut(child).expect("its tab shows it").typing.comes_back(&have.run));
    let run = if back.is_some() { have.as_ref().expect("it is back").run.clone() } else { cx.random_secret().reveal()[..16].to_string() };
    if back.is_none() {
        cx.model[Terminals].screen_mut(child).expect("its tab shows it").typing.comes(run.clone());
    }
    let since = cx.unit();
    let tail = &cx.model[Terminals].screen(child).expect("its tab shows it").tail;
    // (what it has of another run is of no use: that can be another program)
    let goes_on = back.flatten().zip(have.as_ref().and_then(|have| tail.at(have.offset.get())));
    let (place, needs) = (goes_on.map_or(tail.end(), |(_, place)| place), goes_on.is_none().then_some(since));
    let lacks = Some(goes_on.map_or(Lacks::default(), |(lacks, _)| lacks));
    viewer.of = Some(Told { child, run, takes: false, credit: 0, place, on_their_way: 0, needs, lacks, may_have_older: back == Some(None) });
    let to = viewer.asked.take().map_or(TerminalTo::Channel(at.1), TerminalTo::Attach);
    cx.model[Terminals].viewers.insert(new, viewer);
    say_where(cx, new, to);
    // (what it typed may have been refused, and it lost its link before it heard that)
    if back.is_some() && have.is_some_and(|have| cx.model[Terminals].screen_mut(child).expect("its tab shows it").typing.stands_for(&have.run).1 > have.refused.get()) {
        warns(cx, new);
    }
    keyboard(cx, child);
    size::lays_out(cx, new);
    goes(cx, new.0);
}
/// From where on it is sent what is printed, and what it types is taken.
fn say_where(cx: &mut Cx<'_>, at: At, to: TerminalTo) {
    let terminals = &mut cx.model[Terminals];
    let viewer = terminals.viewers.get(&at).expect("it is there");
    let (tab, takes) = (viewer.tab, terminals.takes_from(viewer));
    let told = terminals.told(at);
    (told.takes, told.credit) = (takes, 0);
    let (child, run, output) = (told.child, told.run.clone(), told.place.offset);
    let screen = terminals.screen(child).expect("whoever asks has looked");
    let (taken, refused) = screen.typing.stands_for(&run);
    let count = |n| Count::new(n).unwrap_or(Count::MAX);
    let grid = size::grid(screen.vt.size());
    cx.send(at.0, CoreMessage::TerminalAttached(TerminalAttached { tab, to, channel: at.1, run, output: count(output), input: count(taken), refused: count(refused), takes, grid }));
}
/// Its user hears that what they typed didn't get there. (If the program has ended they see that.)
fn warns(cx: &mut Cx<'_>, at: At) {
    let terminals = &cx.model[Terminals];
    let Some(child) = terminals.viewers.get(&at).filter(|it| terminals.may_touch(it)).and_then(Viewer::child) else { return };
    let text = match terminals.screen(child).expect("somebody may type there").typing.reads() {
        Reads::Yes => "The program in this terminal isn't reading. The end of what you typed or pasted didn't get there.",
        Reads::NoMore => "The program in this terminal reads no more. What you type there goes nowhere.",
        Reads::HasEnded => return,
    };
    cx.send(at.0, CoreMessage::Toast(Toast { text: Line::cleaned(text), tone: Tone::Warning }));
}

// ---- what they say

pub fn said_on(cx: &mut Cx<'_>, link: LinkId, channel: Channel, said: OnChannel) {
    let at = (link, channel);
    let terminals = &mut cx.model[Terminals];
    // (one that is over, or was for a terminal that its tab doesn't show any more)
    let Some(viewer) = terminals.viewers.change(&at) else { return };
    let Some(told) = viewer.of.as_mut().filter(|told| terminals.children.get(&told.child).is_some()) else { return };
    match said {
        OnChannel::Took(bytes) => {
            told.may_have_older &= bytes == 0 || told.on_their_way == 0;
            told.on_their_way = told.on_their_way.saturating_sub(bytes as usize);
            goes(cx, link);
        }
        OnChannel::Fits(grid) => {
            viewer.fits = Some(size::of(grid));
            size::lays_out(cx, at);
        }
        OnChannel::Focus(gained) => {
            let child = told.child;
            viewer.has_keyboard = gained;
            keyboard(cx, child);
            if gained && cx.model[Terminals].viewers.get(&at).is_some_and(|it| cx.model[Terminals].may_touch(it)) {
                size::takes_over(cx, at);
            }
        }
        OnChannel::Typed { by_user, offset, bytes } => typed(cx, at, by_user, offset, &bytes),
    }
}
/// The program hears of it if it asked (mode 1004): it has the keyboard for as long as anybody has it there who may type.
fn keyboard(cx: &mut Cx<'_>, child: ChildKey) {
    let terminals = &mut cx.model[Terminals];
    let has = terminals.viewers.iter().any(|(_, it)| it.has_keyboard && it.child() == Some(child) && terminals.may_touch(it));
    let Some(screen) = terminals.screen_mut(child).filter(|screen| screen.has_keyboard != has) else { return };
    screen.has_keyboard = has;
    if screen.vt.terminal().dec_mode(1004) == Some(true) {
        screen.answers(&encode_focus(has));
        typing::send(cx, child);
    }
}
fn typed(cx: &mut Cx<'_>, at: At, by_user: bool, offset: u64, bytes: &[u8]) {
    // (what Deckhand typed itself stands before this)
    if let Some(child) = cx.model[Terminals].viewers.get(&at).and_then(Viewer::child) {
        typing::counts(cx, child);
    }
    let terminals = &mut cx.model[Terminals];
    let viewer = terminals.viewers.get(&at).expect("whoever asks has looked");
    let (may_touch, takes, who) = (terminals.may_touch(viewer), terminals.takes_from(viewer), viewer.who.clone());
    let Told { child, run, takes: was_told, .. } = viewer.of.as_ref().expect("whoever asks has looked");
    // (it knows that nothing is taken, or it needn't know: the mouse has only moved, and this program never reads again)
    if !was_told || !by_user && may_touch && !takes {
        return;
    }
    if !may_touch {
        begins_anew(cx, at);
        return;
    }
    let (child, run) = (*child, run.clone());
    let typing = &mut terminals.screen_mut(child).expect("it has a viewer").typing;
    match typing.typed(&run, offset, bytes, by_user) {
        Typed::Took(new) => {
            let sent_off = typing::is_sent_off(bytes).then(|| typing.end());
            terminals.told(at).credit += new;
            if by_user && new > 0 {
                cx.model[Terminals].has_key.insert((), ());
                // (the program hears of the size before the key)
                size::takes_over(cx, at);
                cx.tell(News::Typed { child, by: who, sent_off });
            }
            typing::send(cx, child);
            goes(cx, at.0);
        }
        Typed::Refused { again } => {
            let new = begins_anew(cx, at);
            if !again {
                warns(cx, new);
            }
        }
    }
}
/// What it has sent and wasn't taken is dropped: on another channel it goes on where the core is.
fn begins_anew(cx: &mut Cx<'_>, at: At) -> At {
    let new = (at.0, cx.new_channel());
    let terminals = &mut cx.model[Terminals];
    let mut viewer = terminals.viewers.remove(&at).expect("it is there");
    let told = viewer.of.as_mut().expect("it was told");
    told.on_their_way = 0;
    let child = told.child;
    if let Some(decides) = terminals.screen_mut(child).and_then(|screen| screen.decides.as_mut()).filter(|it| it.at == Some(at)) {
        decides.at = Some(new);
    }
    terminals.viewers.insert(new, viewer);
    say_where(cx, new, TerminalTo::Channel(at.1));
    keyboard(cx, child);
    goes(cx, new.0);
    new
}

// ---- what they are sent

/// Whether something can go to it now. If not, `flows` comes.
fn has_room(cx: &mut Cx<'_>, link: LinkId) -> bool {
    let has_room = cx.model[Terminals].full.get(&link).is_none() && cx.flows(link);
    if !has_room && cx.model[Terminals].full.get(&link).is_none() {
        cx.model[Terminals].full.insert(link, ());
    }
    has_room
}
/// The link has room again.
pub fn flows(cx: &mut Cx<'_>, link: LinkId) {
    let terminals = &mut cx.model[Terminals];
    terminals.full.remove(&link);
    let children: BTreeSet<_> = terminals.viewers.iter().filter(|((of, _), _)| *of == link).filter_map(|(_, it)| it.child()).collect();
    goes(cx, link);
    children.into_iter().for_each(|child| let_go(cx, child));
}
/// Sends what is owed on this link, as far as it has room: one piece for each in turn. If it is the turn of somebody who needs a
/// picture, the room is theirs: `goes_on` makes it at once.
fn goes(cx: &mut Cx<'_>, link: LinkId) {
    loop {
        let (terminals, now) = (&cx.model[Terminals], cx.now().mono);
        let its = terminals.viewers.iter().filter(|((of, _), _)| *of == link);
        let Some((_, at, owed)) = its.filter_map(|(at, it)| Some((it.turn, *at, terminals.owes(it, now)?))).min_by_key(|(turn, at, _)| (*turn, *at)) else { return };
        if !has_room(cx, link) {
            return;
        }
        match owed {
            Owed::Picture => return,
            Owed::Credit(count) => sends_credit(cx, at, count),
            Owed::Next(next) => sends_next(cx, at, next),
        }
    }
}
fn sends_credit(cx: &mut Cx<'_>, at: At, count: usize) {
    let now = u32::try_from(count).unwrap_or(u32::MAX);
    cx.model[Terminals].told(at).credit -= now as usize;
    let mut frame = Vec::new();
    Frame::Credit { channel: at.1, bytes: now }.write(&mut frame);
    cx.show(Sole(()), at.0, frame); // (beside what is its turn: it is a few bytes)
}
fn sends_next(cx: &mut Cx<'_>, at: At, next: Next) {
    let (channel, terminals) = (at.1, &mut cx.model[Terminals]);
    let Told { child, place, .. } = *terminals.told(at);
    let (offset, mut frame) = (place.offset, Vec::new());
    match next {
        Next::Bytes(count) => {
            Frame::Data { channel, offset, bytes: &terminals.screen(child).expect("it is owed something").tail.bytes(place, count) }.write(&mut frame);
            terminals.told(at).on_their_way += count;
        }
        Next::Mark(Mark::Size(grid)) => Frame::Resize { channel, offset, grid }.write(&mut frame),
        Next::Mark(Mark::Scroll) => Frame::Scroll { channel, offset }.write(&mut frame),
    }
    terminals.told(at).place = place.after(next);
    takes_turn(cx, at, frame);
}
/// Makes a picture for this one, and sends it. If there is none now, its terminal has a time for the next attempt.
fn sends_picture(cx: &mut Cx<'_>, at: At) {
    let (now, terminals) = (cx.now().mono, &mut cx.model[Terminals]);
    let viewer = terminals.viewers.get(&at).expect("it needs one");
    let (child, whom) = (viewer.child().expect("it was told"), viewer.whom);
    let Some((frame, lacks)) = picture::make(terminals, (child, whom), at.1, now) else { return };
    let place = terminals.screen(child).expect("it was just drawn").tail.end();
    let told = terminals.told(at);
    told.may_have_older |= told.lacks != Some(Lacks::default());
    (told.place, told.needs, told.lacks) = (place, None, Some(lacks));
    takes_turn(cx, at, frame);
}
fn takes_turn(cx: &mut Cx<'_>, at: At, frame: Vec<u8>) {
    let viewers = &mut cx.model[Terminals].viewers;
    let last = viewers.iter().filter(|((link, _), _)| *link == at.0).map(|(_, it)| it.turn).max();
    viewers.change(&at).expect("it was sent something").turn = last.unwrap_or(0) + 1;
    cx.show(Sole(()), at.0, frame);
}
/// Everybody who looks at it is sent what is new, and those whose picture doesn't do any more get another.
pub(super) fn show(cx: &mut Cx<'_>, child: ChildKey) {
    let terminals = &mut cx.model[Terminals];
    let Some(screen) = terminals.screen_mut(child) else { return };
    screen.typing.shows(&screen.vt);
    let its = terminals.of(child);
    its.iter().map(|(link, _)| *link).collect::<BTreeSet<_>>().into_iter().for_each(|link| goes(cx, link));
    let since = cx.unit();
    for at in its {
        let terminals = &mut cx.model[Terminals];
        let screen = terminals.screen(child).expect("just there");
        let is_behind = |told: &Told| told.needs.is_none() && (told.lacks.is_none_or(|lacks| lacks.shows(&screen.vt)) || screen.tail.lacks(told.place) > VIEWER_BEHIND_MAX);
        if terminals.viewers.get(&at).and_then(|it| it.of.as_ref()).is_some_and(is_behind) {
            terminals.told(at).needs = Some(since);
        }
    }
    let_go(cx, child);
}
fn let_go(cx: &mut Cx<'_>, child: ChildKey) {
    let terminals = &mut cx.model[Terminals];
    let its = terminals.viewers.iter().filter_map(|(_, it)| it.of.as_ref()).filter(|told| told.child == child && told.needs.is_none());
    let first = its.map(|told| told.place).min_by_key(|place| place.offset);
    if let Some(screen) = terminals.screen_mut(child) {
        screen.tail.let_go(first);
    }
}
/// The terminal is another one from now on, so everybody gets a picture of it.
pub(super) fn is_shown_anew(cx: &mut Cx<'_>, child: ChildKey) {
    let since = cx.unit();
    let terminals = &mut cx.model[Terminals];
    terminals.no_picture.retain(|(of, _), _| *of != child);
    for at in terminals.of(child) {
        let told = terminals.told(at);
        (told.needs, told.lacks) = (Some(since), None);
    }
}

/// What is left to do, a part of it each turn: whoever doesn't know what its tab shows is told, and one picture is made, for
/// whoever has waited longest. `has_time`: for that.
pub fn goes_on(cx: &mut Cx<'_>, has_time: bool) {
    let terminals = &cx.model[Terminals];
    let behind: Vec<_> = terminals.viewers.iter().filter(|(_, it)| terminals.is_behind_its_tab(it)).map(|(at, _)| *at).collect();
    behind.into_iter().for_each(|at| tell(cx, at));
    let now = cx.now().mono;
    let waits = cx.model[Terminals].need_pictures().filter(|(when, ..)| *when <= now).map(|(_, since, at)| (since, at)).min();
    let Some((_, at)) = waits.filter(|(_, (link, _))| has_time && has_room(cx, *link)) else { return };
    sends_picture(cx, at);
    let rest = now.after(2 * cx.took());
    cx.model[Terminals].pictures_from.insert((), rest);
    // (what was held for a picture goes meanwhile)
    let links: BTreeSet<_> = cx.model[Terminals].viewers.iter().map(|((link, _), _)| *link).collect();
    links.into_iter().for_each(|link| goes(cx, link));
}

/// Deckhand itself has typed or pasted into this terminal for somebody. **Whoever does that calls this, too:** every view of it
/// goes down to where it shows, as it does where the user types. It has its place behind all that was printed before.
pub fn scrolls_down(cx: &mut Cx<'_>, child: ChildKey) {
    if let Some(screen) = cx.model[Terminals].screen_mut(child) {
        screen.tail.marked(Mark::Scroll);
        show(cx, child);
    }
}

impl Terminals {
    /// What holds between any two turns.
    pub(super) fn check_viewers(&self) {
        for ((link, _), it) in self.viewers.iter() {
            let on_link = self.viewers.iter().filter(|((other, _), other_it)| other == link && other_it.tab == it.tab).count();
            assert_eq!(on_link, 1, "a tab is on a link once");
            assert!(it.of.is_none() || it.asked.is_none(), "who asked is told once");
            let Some(told) = &it.of else { continue };
            let its_run = self.viewers.iter().filter(|(_, other)| other.of.as_ref().is_some_and(|other| other.run == told.run)).count();
            assert_eq!(its_run, 1, "one counts under a name");
            assert!(told.on_their_way <= VIEWER_CREDIT);
            let screen = self.screens.get(&told.child).expect("nobody looks at what isn't there");
            let _ = screen.typing.stands_for(&told.run);
            if told.needs.is_none() {
                assert!(screen.tail.has(told.place) && screen.tail.lacks(told.place) <= VIEWER_BEHIND_MAX, "it needs a picture");
            }
            let is_held_back = self.let_go().next().is_some() || self.full.get(link).is_some() || self.need_pictures().any(|(.., (other, _))| other == *link);
            assert!(is_held_back || self.owes(it, Moment(0)).is_none(), "something waits here, and its link has room");
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
