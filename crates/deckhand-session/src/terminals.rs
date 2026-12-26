//! The terminals that the window shows: which channel each has on this link, how far it was read, and what was typed that the
//! core hasn't taken yet. (`message`, promise 10.)

use std::collections::{BTreeMap, VecDeque};

use deckhand_protocol::{
    error::Refusal,
    frame::{Channel, Frame, Grid, SnapshotFormat},
    id::TabId,
    limits::CHUNK_BYTES_MAX,
    message::{ClientMessage, PictureFormat, TerminalAttach, TerminalAttached, TerminalDetach, TerminalGone, TerminalPlace, TerminalTo},
    number::Count,
};

use crate::{
    io::{Link, Piece},
    requests::Nonsense,
    session::{News, says},
};

/// So much can be typed that the core hasn't taken yet: a large paste, while a program reads slowly.
const TYPED_MAX: usize = 8 << 20;
/// What was read is given back in pieces of this, and the rest once nothing more is here.
const GIVES_BACK: u32 = 64 << 10;

/// What a terminal's screen hears, in its order.
#[derive(Debug, Clone, PartialEq)]
pub enum InTerminal {
    /// It is on this link now. `is_new`: it is another program, or was forgotten: drop all that is shown. Else it goes on where it
    /// was, maybe with a picture first. `takes`: whether anything typed is taken.
    On {
        is_new: bool,
        takes: bool,
        grid: Grid,
    },
    /// The whole picture, in place of all before it.
    Picture {
        grid: Grid,
        format: SnapshotFormat,
        bytes: Vec<u8>,
    },
    Bytes(Vec<u8>),
    Size(Grid),
    /// Deckhand has typed something there: whoever scrolled back goes down.
    GoDown,
    /// So many bytes that were typed last never got to the program, and won't. `is_refused`: it didn't take them. Else it is
    /// another one now, or gone, and nobody knows.
    NotTyped {
        bytes: usize,
        is_refused: bool,
    },
    /// It can't be shown, or not any more. Whoever still wants it attaches anew.
    Gone(Refusal),
}

#[derive(Default)]
struct Terminal {
    /// The number that it was asked for with last.
    asked: u64,
    channel: Option<Channel>,
    run: Option<String>,
    /// So much of its output was handed on. `None`: it was given no picture yet, and nothing to go on from.
    read: Option<u64>,
    /// Handed on, and not given back yet.
    owes: u32,
    takes: bool,
    /// So much of what was typed the core has taken, and how often it refused something.
    taken: u64,
    refused: u64,
    /// All after that, each with whether the terminal said it by itself.
    typed: VecDeque<(bool, Vec<u8>)>,
    typed_bytes: usize,
    fits: Option<Grid>,
    has_keyboard: bool,
}

#[derive(Default)]
pub struct Terminals {
    all: BTreeMap<TabId, Terminal>,
    /// The number of the last `terminal.attach`.
    last: u64,
}

fn count(n: u64) -> Count {
    Count::new(n).unwrap_or(Count::MAX)
}

impl Terminals {
    // ---- what the window wants

    /// `link`: if there is a live one.
    pub fn attach(&mut self, link: Option<&Link>, tab: TabId) {
        let it = self.all.entry(tab).or_default();
        (it.channel, it.owes) = (None, 0);
        if let Some(link) = link {
            self.last += 1;
            it.asked = self.last;
            let have = it.run.clone().zip(it.read).map(|(run, read)| TerminalPlace { run, offset: count(read), refused: count(it.refused) });
            says(link, &ClientMessage::TerminalAttach(TerminalAttach { tab, attach: count(self.last), formats: vec![PictureFormat::Ghostty, PictureFormat::Vt], have }));
        }
    }
    pub fn attach_all(&mut self, link: &Link) {
        self.all.keys().copied().collect::<Vec<_>>().into_iter().for_each(|tab| self.attach(Some(link), tab));
    }
    /// What was typed and isn't on its way on this link never will be: that is told.
    pub fn detach(&mut self, link: Option<&Link>, tab: TabId) -> Option<News> {
        let it = self.all.remove(&tab)?;
        link.inspect(|link| says(link, &ClientMessage::TerminalDetach(TerminalDetach { tab })));
        not_typed(it.channel.is_none().then_some((it.typed_bytes, false))).map(|what| News::Terminal(tab, what))
    }
    /// `false`: none of it was taken, and never will be.
    pub fn types(&mut self, link: &Link, tab: &TabId, by_itself: bool, bytes: &[u8]) -> bool {
        let Some(it) = self.all.get_mut(tab).filter(|it| it.takes && it.read.is_some() && it.typed_bytes + bytes.len() <= TYPED_MAX) else { return false };
        let Some(channel) = it.channel else { return false };
        for piece in bytes.chunks(CHUNK_BYTES_MAX as usize) {
            sends(link, channel, it.taken + it.typed_bytes as u64, by_itself, piece);
            it.typed.push_back((by_itself, piece.into()));
            it.typed_bytes += piece.len();
        }
        true
    }
    pub fn fits(&mut self, link: Option<&Link>, tab: &TabId, grid: Grid) {
        let Some(it) = self.all.get_mut(tab).filter(|it| it.fits != Some(grid)) else { return };
        it.fits = Some(grid);
        it.says_itself(link, true, false);
    }
    pub fn focus(&mut self, link: Option<&Link>, tab: &TabId, gained: bool) {
        let Some(it) = self.all.get_mut(tab).filter(|it| it.has_keyboard != gained) else { return };
        it.has_keyboard = gained;
        it.says_itself(link, false, true);
    }
    /// All that was handed on has been read. `last`: nothing more is here now.
    pub fn gives_back(&mut self, link: &Link, last: bool) {
        for it in self.all.values_mut().filter(|it| it.owes >= if last { 1 } else { GIVES_BACK }) {
            if let Some(channel) = it.channel {
                link.send(&Frame::Credit { channel, bytes: it.owes });
            }
            it.owes = 0;
        }
    }

    // ---- links

    pub fn lost(&mut self) {
        self.all.values_mut().for_each(|it| (it.channel, it.owes) = (None, 0));
    }
    /// No link follows by itself. Where the core has taken only some of what was typed, the next one begins with a new picture.
    pub fn gives_up(&mut self) -> impl Iterator<Item = News> {
        self.all.iter_mut().filter(|(_, it)| it.typed_bytes > 0).filter_map(|(tab, it)| {
            let was = std::mem::take(it);
            (it.fits, it.has_keyboard) = (was.fits, was.has_keyboard);
            not_typed(Some((was.typed_bytes, false))).map(|what| News::Terminal(*tab, what))
        })
    }

    // ---- what comes

    /// Which of them it is for. What names neither the last number nor the channel is of something that is over.
    fn meant(&mut self, tab: &TabId, to: &TerminalTo) -> Option<&mut Terminal> {
        self.all.get_mut(tab).filter(|it| match to {
            TerminalTo::Attach(attach) => it.channel.is_none() && attach.get() == it.asked,
            TerminalTo::Channel(channel) => it.channel == Some(*channel),
        })
    }
    pub fn attached(&mut self, link: &Link, on: TerminalAttached) -> Result<Vec<News>, Nonsense> {
        let Some(it) = self.meant(&on.tab, &on.to) else { return Ok(vec![]) };
        let is_new = it.read.is_none() || it.run.as_ref() != Some(&on.run);
        let mut lost = None;
        if is_new {
            let (bytes, fits, has_keyboard) = (it.typed_bytes, it.fits, it.has_keyboard);
            *it = Terminal { run: Some(on.run), taken: on.input.get(), fits, has_keyboard, ..Terminal::default() };
            lost = Some((bytes, false));
        } else {
            it.has_taken(on.input.get().checked_sub(it.taken))?;
            // (the core has never heard of the rest, unless it refused something)
            if on.refused.get() > it.refused || !on.takes {
                lost = Some((it.forgets_typed(), true));
            }
        }
        (it.channel, it.owes, it.takes, it.refused) = (Some(on.channel), 0, on.takes, on.refused.get());
        it.says_itself(Some(link), true, it.has_keyboard);
        let mut offset = it.taken;
        for (by_itself, piece) in &it.typed {
            sends(link, on.channel, offset, *by_itself, piece);
            offset += piece.len() as u64;
        }
        let news = |what| News::Terminal(on.tab, what);
        let on = news(InTerminal::On { is_new, takes: on.takes, grid: on.grid });
        Ok(not_typed(lost).map(news).into_iter().chain([on]).collect())
    }
    pub fn gone(&mut self, gone: TerminalGone) -> Vec<News> {
        let TerminalGone { tab, to, refusal } = gone;
        if self.meant(&tab, &to).is_none() {
            return vec![];
        }
        let lost = self.all.remove(&tab).map(|it| (it.typed_bytes, false));
        not_typed(lost).into_iter().chain([InTerminal::Gone(refusal)]).map(|what| News::Terminal(tab, what)).collect()
    }
    /// Something on a channel. (One that is over isn't anybody's.)
    pub fn piece(&mut self, channel: Channel, piece: Piece) -> Result<Option<News>, Nonsense> {
        let Some((tab, it)) = self.all.iter_mut().find(|(_, it)| it.channel == Some(channel)) else { return Ok(None) };
        let is_next = |offset| if it.read == Some(offset) { Ok(()) } else { Err("a terminal's output with a gap in it") };
        let what = match piece {
            Piece::Data { offset, bytes } => {
                is_next(offset)?;
                it.read = Some(offset + bytes.len() as u64);
                it.owes = it.owes.saturating_add(bytes.len() as u32);
                InTerminal::Bytes(bytes)
            }
            Piece::Snapshot { offset, grid, format, bytes } => {
                it.read = Some(offset);
                InTerminal::Picture { grid, format, bytes }
            }
            Piece::Resize { offset, grid } => {
                is_next(offset)?;
                InTerminal::Size(grid)
            }
            Piece::Scroll { offset } => {
                is_next(offset)?;
                InTerminal::GoDown
            }
            Piece::Credit(bytes) => return it.has_taken(Some(bytes.into())).map(|()| None),
            Piece::Close => return Ok(None),
        };
        Ok(Some(News::Terminal(*tab, what)))
    }
}
fn not_typed(lost: Option<(usize, bool)>) -> Option<InTerminal> {
    lost.filter(|(bytes, _)| *bytes > 0).map(|(bytes, is_refused)| InTerminal::NotTyped { bytes, is_refused })
}
fn sends(link: &Link, channel: Channel, offset: u64, by_itself: bool, bytes: &[u8]) {
    link.send(&if by_itself { Frame::Report { channel, offset, bytes } } else { Frame::Data { channel, offset, bytes } });
}

impl Terminal {
    /// How large its place is, and whether it has the keyboard.
    fn says_itself(&self, link: Option<&Link>, size: bool, keyboard: bool) {
        let (Some(link), Some(channel)) = (link, self.channel) else { return };
        if let Some(grid) = self.fits.filter(|_| size) {
            link.send(&Frame::Resize { channel, offset: 0, grid });
        }
        if keyboard {
            link.send(&Frame::Focus { channel, gained: self.has_keyboard });
        }
    }
    /// The core has taken so much more. `None`: less than before.
    fn has_taken(&mut self, more: Option<u64>) -> Result<(), Nonsense> {
        let mut left = more.filter(|more| *more <= self.typed_bytes as u64).ok_or("a terminal has taken something that was never typed, or not any more")? as usize;
        (self.taken, self.typed_bytes) = (self.taken + left as u64, self.typed_bytes - left);
        while left > 0 {
            let (_, first) = self.typed.front_mut().expect("so much was typed");
            if first.len() > left {
                first.drain(..left);
                break;
            }
            left -= first.len();
            self.typed.pop_front();
        }
        Ok(())
    }
    fn forgets_typed(&mut self) -> usize {
        self.typed.clear();
        std::mem::take(&mut self.typed_bytes)
    }
}
