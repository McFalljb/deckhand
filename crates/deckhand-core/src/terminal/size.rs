//! How large a terminal is. **The viewer that typed last, or got the keyboard, decides** (D3 of the plan). Not one that only
//! looks, scrolls or moves the mouse, and not one whose layout comes late: it is told the size, and scales or scrolls.
//!
//! Where nobody has decided yet, this machine's own window does with what it shows, as in v1: a pane beside the one with the
//! keyboard would never get its size otherwise. That is so for a terminal that a core before this one had. One that is started
//! for a pane belongs to whoever shows that pane. And whoever has decided and comes back, over a new link or as a new run of
//! the same browser, still does.

use std::collections::BTreeMap;

use deckhand_holder_wire::{ChildKey, launch::Size, message::ToHolder};
use deckhand_protocol::{
    caller::Caller,
    frame::Grid,
    id::{PaneId, TabId},
    message::{PaneRoom, Panes},
};

use super::{Sole, Terminals, tail::Mark, typing, viewers::At, vt::Read};
use crate::{
    engine::{Cx, LinkId, io::Effect},
    model::Model,
};

/// What a terminal has that nobody said anything of.
pub const DEFAULT: Size = Size { columns: 80, rows: 24, width: 0, height: 0 };

/// Who decides over a terminal's size.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Decides {
    pub who: Caller,
    /// `None`: they didn't look at it yet.
    pub at: Option<At>,
}

pub fn of(grid: Grid) -> Size {
    let Grid { cols, rows, width, height } = grid;
    Size { columns: cols, rows, width, height }
}
pub fn grid(size: Size) -> Grid {
    let Size { columns, rows, width, height } = size;
    Grid { cols: columns, rows, width, height }
}

// ---- before it starts

/// How one client has laid its panes out.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LaidOut {
    pub sizes: BTreeMap<PaneId, Size>,
    /// What all panes of a session share, if it said so.
    pub room: Option<PaneRoom>,
}
impl LaidOut {
    pub fn of(said: Panes) -> Self {
        let Panes { panes, room } = said;
        Self { sizes: panes.into_iter().map(|it| (it.pane, of(it.grid))).collect(), room }
    }
}
/// What `of` finds in the layout of whoever asks. Else in that of this machine's window, else in anybody's.
fn laid_out<T>(model: &Model, by: Option<LinkId>, of: impl Fn(&LaidOut) -> Option<T>) -> Option<(LinkId, T)> {
    let is_window = |link: LinkId| model.engine.links().any(|(id, it)| *id == link && matches!(it.caller, Some(Caller::UserHere {})));
    let all = model.terminal.panes.iter().filter_map(|(link, it)| Some((*link, of(it)?)));
    all.min_by_key(|(link, _)| (Some(*link) != by, !is_window(*link)))
}
/// How much room all panes of a session have together. The one whose layout `size_for` would go by says it. `by`: over which link
/// it is asked. `None`: nobody has said it.
pub fn room_for(model: &Model, by: Option<LinkId>) -> Option<PaneRoom> {
    laid_out(model, by, |it| it.room).map(|(_, room)| room)
}

/// What a new terminal starts with, and who shows its pane: they decide from then on. Nobody: the size is only a guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartsWith {
    pub size: Size,
    pub shown_by: Option<LinkId>,
}
/// `said`: what the command said, that came over `by`. `pane`: where the tab is. `beside`: another tab in that pane, or the one
/// that its user has just left.
///
/// If the command said that the pane isn't laid out yet, ask this again at each `News::Panes` until `by` shows that pane
/// (`Terminals::shows_pane`), for as long as you want to wait.
pub fn size_for(model: &Model, by: Option<LinkId>, said: Option<Grid>, pane: Option<PaneId>, beside: Option<TabId>) -> StartsWith {
    let terminals = &model.terminal;
    if let Some(grid) = said {
        return StartsWith { size: of(grid), shown_by: by };
    }
    if let Some((link, size)) = laid_out(model, by, |it| it.sizes.get(&pane?).copied()) {
        return StartsWith { size, shown_by: Some(link) };
    }
    let beside = beside.and_then(|tab| terminals.shown.get(&tab)).and_then(|shown| terminals.screens.get(&shown.child));
    let size = beside.map(|screen| screen.vt.size()).or_else(|| terminals.last_size.get(&()).copied());
    StartsWith { size: size.unwrap_or(DEFAULT), shown_by: None }
}

// ---- while it runs

/// This viewer typed, or got the keyboard.
pub(super) fn takes_over(cx: &mut Cx<'_>, at: At) {
    let terminals = &mut cx.model.terminal;
    let Some((viewer, child)) = terminals.viewers.get(&at).and_then(|it| Some((it, it.child()?))) else { return };
    let decides = Some(Decides { who: viewer.who.clone(), at: Some(at) });
    let fits = viewer.fits;
    let Some(screen) = terminals.screens.get(&child) else { return };
    if screen.decides != decides {
        terminals.screens.get_mut(&child).expect("just there").decides = decides;
    }
    if let Some(size) = fits {
        resize(cx, child, size);
    }
}
/// This viewer has another place for it, or has only just come.
pub(super) fn lays_out(cx: &mut Cx<'_>, at: At) {
    let terminals = &cx.model.terminal;
    let Some((viewer, child)) = terminals.viewers.get(&at).and_then(|it| Some((it, it.child()?))) else { return };
    let Some(screen) = terminals.screens.get(&child).filter(|_| terminals.may_touch(viewer)) else { return };
    let decides = match &screen.decides {
        None => matches!(viewer.who, Caller::UserHere {}),
        Some(it) if it.at == Some(at) => true,
        Some(it) => it.at.is_none_or(|at| terminals.viewers.get(&at).is_none_or(|other| other.child() != Some(child))) && it.who == viewer.who,
    };
    if decides && viewer.fits.is_some() {
        takes_over(cx, at);
    }
}
/// The program, the emulator and all who look get it, each in its place among the bytes. (The program may have set other columns
/// in its terminal itself. Then that is put right, and the program knows its size already.)
fn resize(cx: &mut Cx<'_>, child: ChildKey, size: Size) {
    let terminals = &mut cx.model.terminal;
    let Some(is_known) = terminals.screens.get(&child).map(|screen| screen.vt.size() == size && screen.vt.has(size)) else { return };
    if is_known {
        return;
    }
    let screen = terminals.screens.get_mut(&child).expect("just there");
    let is_new = screen.vt.size() != size;
    // (it can fail for want of memory. Then the terminal is as it was)
    let Ok(answers) = screen.vt.resize(size, Read::First) else { return };
    screen.tail.marked(Mark::Size(grid(size)));
    screen.answers(&answers);
    was_given(terminals, size);
    if is_new {
        cx.tell_holder(Sole(()), &ToHolder::Resize { key: child, size }, Effect::Looks).expect("a size that was read");
    }
    typing::send(cx, child);
    super::viewers::show(cx, child);
}
/// A viewer's place had this size: the next terminal that nobody shows yet gets the same.
pub(super) fn was_given(terminals: &mut Terminals, size: Size) {
    if terminals.last_size.get(&()) != Some(&size) {
        terminals.last_size.insert((), size);
    }
}
/// There is a link to the holder again, and the program has this size there. If it was given another one meanwhile, that is lost.
pub(super) fn stands(cx: &mut Cx<'_>, child: ChildKey, has: Option<Size>) {
    let Some(size) = cx.model.terminal.screens.get(&child).map(|screen| screen.vt.size()).filter(|size| has != Some(*size)) else { return };
    cx.tell_holder(Sole(()), &ToHolder::Resize { key: child, size }, Effect::Looks).expect("a size that was read");
}

#[cfg(test)]
mod tests;
