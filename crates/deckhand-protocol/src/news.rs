//! What an agent is told: the results of what it started, messages, answers. Each one reaches it by `wait` **or** as a
//! notice, never both, and never is lost on the way (`docs/plans/rust-core-rewrite.md` §3.14 D).
//!
//! **How far a piece of news is stands at the piece, and nowhere else** ([`Is`]): it waits, it was given to somebody, or its agent has
//! said that it was shown it. Who takes some along just now is one value, too (`Way`). Everything else follows from the two each time it
//! is asked: whether a notice may go, what a `wait` is answered with, and whether somebody has to be told that there is something.
//!
//! 1. What happens is a [`Piece`], with a number that counts up for its agent.
//! 2. While a turn runs or a `wait` is open no notice is sent: only `wait` takes some. **What somebody says to this agent isn't a notice:**
//!    a word goes into the turn that runs ([`Queue::into_turn`]), and what nobody was given yet stands behind it from then on.
//! 3. When the turn ends, what is left goes out as one batch. While that is on its way, a `wait` gets the same batch, with
//!    the same numbers, instead of "nothing".
//! 4. Whoever shows a batch to the agent says up to which number it did. Only then those count as shown.
//!
//! **An attempt has an owner and an end.** It ends when its batch was shown, or some of it, when its owner says that it couldn't be, or
//! when that owner is gone. Then what is left goes again: at once if some was shown, and else whoever is only told that there is something
//! hears of it after a while, so that nobody goes round in a circle. Who comes by themselves gets it at once.
//!
//! **A batch that nobody confirms holds back nothing newer,** for whoever has it can have been stopped before it was shown. Once something
//! that begins a turn has happened since, it goes over the same link too, and the batch once more with it. **What the batch had no room for**
//! waits for the word that it was shown, as long as one is to come: the batch has something for which a turn begins (or, in a turn, a word),
//! and no turn began or ended since. Else the rest goes right after it.
//!
//! **What is quiet** begins no turn, and ends no `wait` but one that is for it. It goes along with whatever goes next. **What isn't
//! wanted any more** can be taken back until it was given to somebody (`withdraw`), and not after that. What is for a place in its agent's
//! conversation is taken from everybody once the agent is elsewhere (`revoke`). Whoever told it has to know then where else it is.
//!
//! A batch has as much as there is room for, whole pieces and one at least. The rest still waits, and nobody can say that it
//! was shown.
//!
//! A batch whose way broke comes again, each piece with the number it had. **It can be longer by then:** what happened
//! meanwhile comes along. So whoever shows it goes by the numbers, and leaves out those that it has shown. A program that
//! dies between showing and saying so repeats a piece, and never loses one.
//!
//! **A piece that this build can't read isn't among [`Pieces`],** so it is never given and never counts as shown, and holds up no other. A
//! build that can read it finds it before some that were given since ([`Queue::again`]), and tells it as if it had just happened.
//!
//! A `wait` belongs to the request that opened it. Another one takes its place, since a harness that broke off a tool call
//! doesn't always say so. The answer to the first is in [`Closing`], as it is when a hook ends one.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    agent::{LeftOutNews, News, NewsItem, TaskRow},
    command::agents::WaitReply,
    error::{ErrorCode, Refusal},
    id::RequestId,
    number::Count,
    text::Wall,
};

/// So many of the last ones are kept for a `wait` that finds nothing new and nothing that runs.
pub const LAST_MAX: usize = 10;
/// So many wait for one agent. With one more the oldest goes that owes nobody anything, and `NewsItem::LeftOut` says how many did. Never an
/// answer, a reply or a message that expects one: of those there are only as many as somebody asked for, and that has bounds of its own.
pub const WAITING_MAX: usize = 500;

/// How far a piece of news is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    /// Its agent has said that it was shown it.
    Shown,
    /// Somebody took it along once, and nobody has said that it was shown.
    Given,
    #[default]
    Waits,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub news: News,
    #[serde(default)]
    pub is: Is,
    /// Somebody took it along, and then it got another number (`Queue::again`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub was_given: bool,
}
impl From<News> for Piece {
    fn from(news: News) -> Self {
        Self { news, is: Is::Waits, was_given: false }
    }
}
impl Piece {
    fn seq(&self) -> u64 {
        self.news.seq.get()
    }
    fn is_loud(&self) -> bool {
        self.news.quiet != Some(true)
    }
    /// Somebody wants it, or is to be told that some are gone.
    fn never_goes(&self) -> bool {
        matches!(self.news.news, NewsItem::Answer(_) | NewsItem::Item(_) | NewsItem::Reply(_) | NewsItem::LeftOut(_)) || expects_reply(&self.news.news)
    }
}
fn expects_reply(news: &NewsItem) -> bool {
    matches!(news, NewsItem::Mail(mail) if mail.expects_reply)
}

/// The news of one agent, wherever they are kept.
pub trait Pieces {
    /// By their numbers, the oldest first.
    fn all(&self) -> impl DoubleEndedIterator<Item = &Piece> + Clone;
    /// A new one, or one that has the number of another.
    fn put(&mut self, piece: Piece);
    fn take(&mut self, seq: Count) -> Option<Piece>;
}
/// Of all: those that nobody has said were shown.
fn held<'a>(all: impl DoubleEndedIterator<Item = &'a Piece>) -> impl DoubleEndedIterator<Item = &'a Piece> {
    all.filter(|piece| piece.is != Is::Shown)
}
/// Whether something is held that begins a turn.
pub fn wakes<'a>(all: impl DoubleEndedIterator<Item = &'a Piece>) -> bool {
    held(all).any(Piece::is_loud)
}

/// Whether anything goes to an agent now, and by whom. `By`: a link, a program, whoever can say that it was shown or is gone.
#[derive(Debug, Clone, PartialEq, Default)]
enum Way<By> {
    #[default]
    Open,
    /// Whoever could take it there knows that there is something, up to this number.
    Offered(u64),
    /// What was given from this number up to that one is on its way. `knows`: what there was up to this one was left for later, or went.
    Goes { by: By, from: u64, upto: u64, knows: u64 },
    /// The last attempt failed. Until then it isn't offered again.
    Rests { until: u64 },
}

/// What is to be told to one agent, beside its [`Pieces`].
#[derive(Debug, Clone, PartialEq)]
pub struct Queue<By> {
    /// The number of the last piece there was.
    last: u64,
    /// Up to this one they were for a conversation that is over.
    before: u64,
    wait: Option<Wait>,
    way: Way<By>,
}
impl<By> Default for Queue<By> {
    fn default() -> Self {
        Self { last: 0, before: 0, wait: None, way: Way::Open }
    }
}
/// The `wait` that is open.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wait {
    request: RequestId,
    /// The last piece there was when it was opened.
    after: u64,
}

/// What a call `gives` that can end a `wait`.
#[derive(Debug, Clone, PartialEq)]
#[must_use = "the `wait` that it closed needs its answer"]
pub struct Closing<T> {
    pub closed: Option<Closed>,
    pub gives: T,
}
/// A `wait` that nobody listens to any more. Its request gets this as its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed(pub RequestId, &'static str);
impl From<Closed> for Refusal {
    fn from(closed: Closed) -> Self {
        Self::new(ErrorCode::Cancelled, closed.1)
    }
}

/// A number that the agent was never given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NeverGiven;

impl<By: Clone + PartialEq> Queue<By> {
    /// One that goes on after a run before: `last` is the number of its last piece, so that none is used twice, and `before` that of the
    /// last one of a conversation that is over. What is on its way ended with that run.
    ///
    /// `missed`: what that run couldn't read, the newest [`WAITING_MAX`] of it: once there are as many, all before the first can be among it.
    /// Others that come after those can have been given since, and whoever says that they were shown says nothing of these. So they get a
    /// number at the end, as if they had just happened.
    pub fn again(last: Count, before: Count, missed: &BTreeSet<Count>, pieces: &mut impl Pieces) -> Self {
        let mut again = Self { last: last.get(), before: before.get(), ..Self::default() };
        drop_each(pieces, |piece| piece.seq() <= before.get());
        let was_missed = |seq: &Count| missed.contains(seq) || missed.len() >= WAITING_MAX && Some(seq) < missed.first();
        let late: Vec<_> = held(pieces.all()).map(|piece| piece.news.seq).filter(was_missed).collect();
        for seq in late {
            let Piece { news, is, was_given } = pieces.take(seq).expect("just seen");
            again.adds(pieces, Piece { was_given: was_given || is == Is::Given, ..news.into() });
        }
        // (one more than there may be, if there were as many as that without it)
        makes_room(pieces, WAITING_MAX);
        keeps_last(pieces);
        again
    }

    /// `quiet`: see above. **A message that expects a reply is never quiet,** whatever is said, and ends every `wait`: whoever sent it
    /// waits, too, and perhaps for longer than it is worth.
    pub fn happened(&mut self, pieces: &mut impl Pieces, at: Wall, news: NewsItem, quiet: bool) -> Count {
        makes_room(pieces, WAITING_MAX - 1);
        let quiet = (quiet && !expects_reply(&news)).then_some(true);
        self.adds(pieces, News { seq: self.last(), at, news, quiet }.into())
    }
    fn adds(&mut self, pieces: &mut impl Pieces, mut piece: Piece) -> Count {
        self.last += 1;
        piece.news.seq = self.last();
        pieces.put(piece);
        self.last()
    }

    /// Its agent does something else now: a turn began or is over. So whoever was told that there is something is told once more, and what a
    /// batch had no room for waits for it no longer: nobody may ever say that it was shown.
    pub fn stirs(&mut self) {
        match &mut self.way {
            Way::Offered(_) => self.way = Way::Open,
            Way::Goes { upto, knows, .. } => *knows = *upto,
            Way::Open | Way::Rests { .. } => {}
        }
    }

    /// It isn't wanted any more: the first such one that has never been given to anybody is taken out, and nobody will ever be told it. None:
    /// it isn't here, or counts as told, whether they have looked at it or not.
    pub fn withdraw(&mut self, pieces: &mut impl Pieces, which: impl Fn(&NewsItem) -> bool) -> Option<NewsItem> {
        let seq = pieces.all().find(|piece| piece.is == Is::Waits && !piece.was_given && which(&piece.news.news))?.news.seq;
        pieces.take(seq).map(|piece| piece.news.news)
    }

    /// None of these is for its agent where that is now, whoever was given it and whether it was shown: nobody is told it again, also not among
    /// the last ones. They come back as they were. Whoever still says that one was shown changes nothing by it.
    pub fn revoke(&mut self, pieces: &mut impl Pieces, which: impl Fn(&NewsItem) -> bool) -> Vec<Piece> {
        let all: Vec<_> = pieces.all().filter(|piece| which(&piece.news.news)).map(|piece| piece.news.seq).collect();
        let gone: Vec<_> = all.into_iter().filter_map(|seq| pieces.take(seq)).collect();
        if let Way::Goes { from, upto, knows, .. } = &mut self.way
            && gone.iter().any(|piece| piece.is == Is::Given)
        {
            let mut left = pieces.all().filter(|piece| piece.is == Is::Given && (*from..=*upto).contains(&piece.seq())).map(Piece::seq);
            if let Some(first) = left.next() {
                let last = left.next_back().unwrap_or(first);
                // (what of it began a turn can be gone, so nothing waits any more for the word that it was shown)
                (*from, *upto, *knows) = (first, last, last);
            } else {
                self.way = Way::Open;
            }
        }
        gone
    }

    /// The agent waits. The one before is closed, if there is one.
    #[must_use = "the `wait` that it closed needs its answer"]
    pub fn open_wait(&mut self, request: RequestId) -> Option<Closed> {
        self.stirs();
        let before = self.wait.replace(Wait { request, after: self.last });
        before.filter(|before| before.request != request).map(|before| Closed(before.request, "Another `wait` took its place."))
    }
    /// The `wait` that is open.
    pub fn waits(&self) -> Option<RequestId> {
        self.wait.map(|wait| wait.request)
    }
    /// Whether something is held that ends it: what `is_for` says, a message that expects a reply, and whatever begins a turn if it was
    /// there when it was opened.
    pub fn ends_wait<'a>(&self, all: impl DoubleEndedIterator<Item = &'a Piece>, is_for: impl Fn(&News) -> bool) -> bool {
        let ends = |wait: Wait, piece: &Piece| piece.seq() <= wait.after && piece.is_loud() || expects_reply(&piece.news.news) || is_for(&piece.news);
        self.wait.is_some_and(|wait| held(all).any(|piece| ends(wait, piece)))
    }
    /// The answer to this one, if it is still open, and `by` whom it goes. `says`: what else there is to say.
    pub fn answer(&mut self, pieces: &mut impl Pieces, by: By, request: RequestId, says: Says, room: usize) -> Option<WaitReply> {
        self.wait.take_if(|wait| wait.request == request)?;
        let for_news = says.room_for_news(room);
        let news = self.batch(pieces, by, for_news);
        let told = news.last().map_or(self.last, |news| news.seq.get());
        let more = held(pieces.all()).any(|piece| piece.seq() > told);
        // Nothing new, and nothing to wait for: whoever asks has missed how it ended.
        let last = (news.is_empty() && (says.running.is_empty() || !says.comes)).then(|| last_shown(pieces, for_news));
        Some(says.with(news, last, more, room))
    }
    /// Nobody waits for the answer to this one any more. Whether it was still open.
    pub fn wait_dropped(&mut self, request: RequestId) -> bool {
        self.wait.take_if(|wait| wait.request == request).is_some()
    }

    /// What to send the agent as a notice now, if anything. To look at after everything that `happened`, and whenever a
    /// turn or a `wait` ended. `in_turn`: one of its agent runs.
    pub fn notice(&mut self, pieces: &mut impl Pieces, in_turn: bool, by: By, room: usize) -> Option<Vec<News>> {
        let sent = self.sent();
        self.may_go(pieces.all(), in_turn, Some(&by)).then(|| self.gives(pieces, by, room, self.last, |piece| piece.seq() > sent && piece.is_loud()))
    }
    /// Whether there would be a notice: something is held that isn't quiet, and no other way is open for it. `by`: the link that it would go
    /// over, if there is one.
    pub fn may_go<'a>(&self, all: impl DoubleEndedIterator<Item = &'a Piece>, in_turn: bool, by: Option<&By>) -> bool {
        !in_turn && self.is_free(all, by, Piece::is_loud)
    }
    fn is_free<'a>(&self, all: impl DoubleEndedIterator<Item = &'a Piece>, by: Option<&By>, goes: impl Fn(&Piece) -> bool) -> bool {
        let after = match &self.way {
            Way::Goes { by: owner, knows, .. } if by == Some(owner) => *knows,
            Way::Goes { .. } => return false,
            _ => 0,
        };
        self.wait.is_none() && held(all).any(|piece| piece.seq() > after && goes(piece))
    }
    /// Whether something goes into the turn that runs. `is_word`: what somebody says to this agent.
    pub fn may_go_into_turn<'a>(&self, all: impl DoubleEndedIterator<Item = &'a Piece>, by: &By, is_word: impl Fn(&News) -> bool) -> bool {
        self.is_free(all, Some(by), |piece| is_word(&piece.news))
    }
    /// The words that are held, for the turn that runs, and with them only what was given before: whoever says that it was shown a word says it
    /// of all that has a lower number. So all else gets a number behind the words. Nobody has seen the one that it had.
    pub fn into_turn(&mut self, pieces: &mut impl Pieces, by: By, room: usize, is_word: impl Fn(&News) -> bool) -> Option<Vec<News>> {
        self.may_go_into_turn(pieces.all(), &by, &is_word).then(|| {
            let is_other = |piece: &&Piece| piece.is == Is::Waits && !is_word(&piece.news);
            let last = held(pieces.all()).rfind(|piece| is_word(&piece.news)).expect("just seen").seq();
            let others: Vec<_> = pieces.all().filter(is_other).map(|piece| piece.news.seq).collect();
            if others.first().is_some_and(|first| first.get() < last) {
                others.into_iter().for_each(|seq| {
                    let piece = pieces.take(seq).expect("just seen");
                    self.adds(pieces, piece);
                });
            }
            let sent = self.sent();
            self.gives(pieces, by, room, last, |piece| piece.seq() > sent && is_word(&piece.news))
        })
    }
    /// From when on somebody is to be told that there would be one, who can take it there and doesn't look by themselves. `None`: they know,
    /// or there is none.
    pub fn is_to_be_offered<'a>(&self, all: impl DoubleEndedIterator<Item = &'a Piece> + Clone, in_turn: bool) -> Option<u64> {
        let newest = held(all.clone()).rfind(|piece| piece.is_loud()).filter(|_| self.may_go(all, in_turn, None))?;
        match self.way {
            Way::Offered(upto) if newest.seq() <= upto => None,
            Way::Rests { until } => Some(until),
            _ => Some(0),
        }
    }
    /// They are told.
    pub fn offered(&mut self) {
        self.way = Way::Offered(self.last);
    }
    /// What a hook takes along: at the next prompt, or when a turn ends. For a harness that can't be sent anything. A `wait`
    /// that is still open then has nobody listening.
    pub fn for_hook(&mut self, pieces: &mut impl Pieces, by: By, room: usize) -> Closing<Vec<News>> {
        let closed = self.wait.take().map(|wait| Closed(wait.request, "Its turn is over."));
        Closing { closed, gives: self.batch(pieces, by, room) }
    }

    /// The batch that is on its way, or a new one of all there is: as much as there is room for, and one piece at least. From now on this one
    /// takes it.
    fn batch(&mut self, pieces: &mut impl Pieces, by: By, room: usize) -> Vec<News> {
        let upto = if self.is_under_way() { self.sent() } else { self.last };
        self.gives(pieces, by, room, upto, |_| true)
    }
    /// Up to this one all is on its way.
    fn sent(&self) -> u64 {
        if let Way::Goes { upto, .. } = self.way { upto } else { 0 }
    }
    /// `goes`: for such a one whoever gets the batch does something, and says then that it was shown.
    fn gives(&mut self, pieces: &mut impl Pieces, by: By, room: usize, upto: u64, goes: impl Fn(&Piece) -> bool) -> Vec<News> {
        let from = |after: u64| -> Vec<_> {
            let mut left = Room(room);
            let there = held(pieces.all()).filter(|piece| (after + 1..=upto).contains(&piece.seq())).enumerate();
            there.take_while(|(i, piece)| left.takes(&piece.news) || *i == 0).map(|(_, piece)| piece.clone()).collect()
        };
        let mut batch = from(0);
        // (what goes once more leaves no room for anything newer: whoever has it is given that alone)
        let sent = self.sent();
        if sent < upto && batch.last().is_some_and(|last| last.seq() <= sent) {
            batch = from(sent);
        }
        if let (Some(first), Some(last)) = (batch.first(), batch.last()) {
            self.way = Way::Goes { by, from: first.seq(), upto: last.seq(), knows: if batch.iter().any(goes) { upto } else { last.seq() } };
        }
        batch.iter().filter(|piece| piece.is == Is::Waits).for_each(|piece| pieces.put(Piece { is: Is::Given, ..piece.clone() }));
        batch.into_iter().map(|piece| piece.news).collect()
    }

    /// The agent was shown everything up to this one, says whoever this is. A number that it was never given changes nothing.
    pub fn seen(&mut self, pieces: &mut impl Pieces, by: &By, upto: Count) -> Result<(), NeverGiven> {
        let was_never = |piece: &Piece| piece.is == Is::Waits && piece.seq() <= upto.get();
        if upto.get() > self.last || pieces.all().any(was_never) {
            return Err(NeverGiven);
        }
        let shown: Vec<_> = held(pieces.all()).take_while(|piece| piece.seq() <= upto.get()).cloned().collect();
        let any = !shown.is_empty();
        shown.into_iter().for_each(|piece| pieces.put(Piece { is: Is::Shown, ..piece }));
        keeps_last(pieces);
        // (whoever says it of an older batch hasn't been given this one: that goes on)
        let ends = match &self.way {
            Way::Goes { by: owner, from, upto: goes, .. } => *goes <= upto.get() || owner == by && *from <= upto.get(),
            Way::Rests { .. } => any,
            Way::Open | Way::Offered(_) => false,
        };
        if ends {
            self.way = Way::Open;
        }
        Ok(())
    }

    /// This one won't say any more that its batch was shown: it couldn't be, or it is gone, or another one speaks for the agent now. Until
    /// `again_at` nobody is told of it.
    pub fn broke(&mut self, whose: &By, again_at: u64) {
        if matches!(&self.way, Way::Goes { by, .. } if by == whose) {
            self.way = Way::Rests { until: again_at };
        }
    }
    /// Its program is over, or another one takes its place. What it wasn't told is there for the next one.
    #[must_use = "the `wait` that it closed needs its answer"]
    pub fn program_ended(&mut self) -> Option<Closed> {
        self.way = Way::Open;
        self.wait.take().map(|wait| Closed(wait.request, "The agent that waited has ended."))
    }

    /// Another conversation begins. What the one before wasn't told, and what it was, isn't for this one, and its `wait` is over. The numbers
    /// go on, and what still says that it was shown changes nothing.
    #[must_use = "the `wait` that it closed needs its answer"]
    pub fn begins_anew(&mut self, pieces: &mut impl Pieces) -> Option<Closed> {
        (self.before, self.way) = (self.last, Way::Open);
        drop_each(pieces, |_| true);
        self.wait.take().map(|wait| Closed(wait.request, "Another conversation runs here now."))
    }

    /// Whether a batch is on its way that nobody has confirmed yet.
    pub fn is_under_way(&self) -> bool {
        matches!(self.way, Way::Goes { .. })
    }
    /// The number of the last piece there was, and of the last one for a conversation that is over: what the next run has to know.
    pub fn numbers(&self) -> (Count, Count) {
        (self.last(), counted(self.before))
    }
    fn last(&self) -> Count {
        counted(self.last)
    }
    /// Its invariants.
    pub fn check<'a>(&self, all: impl DoubleEndedIterator<Item = &'a Piece> + Clone) -> Result<(), &'static str> {
        let all = || all.clone();
        let given = |upto| all().any(|piece| piece.is == Is::Given && piece.seq() == upto);
        let rules = [
            (all().zip(all().skip(1)).all(|(one, next)| one.seq() < next.seq()), "its numbers don't count up"),
            (all().zip(all().skip(1)).all(|(one, next)| one.is <= next.is), "one is further than another that comes before it"),
            (all().all(|piece| self.before < piece.seq() && piece.seq() <= self.last), "a number is higher than the last one, or of a conversation that is over"),
            (if let Way::Goes { upto, .. } = self.way { given(upto) } else { true }, "something is on its way that nobody was given"),
            (all().filter(|piece| piece.is == Is::Shown).count() <= LAST_MAX, "too many of the last ones are kept"),
            (held(all()).filter(|piece| !piece.never_goes()).count() <= WAITING_MAX, "too many wait"),
        ];
        rules.into_iter().find(|(holds, _)| !holds).map_or(Ok(()), |(_, what)| Err(what))
    }
}
fn counted(n: u64) -> Count {
    Count::new(n).expect("nobody counts that far")
}
fn drop_each(pieces: &mut impl Pieces, which: impl Fn(&Piece) -> bool) {
    let gone: Vec<_> = pieces.all().filter(|piece| which(piece)).map(|piece| piece.news.seq).collect();
    gone.into_iter().for_each(|seq| _ = pieces.take(seq));
}
fn keeps_last(pieces: &mut impl Pieces) {
    let shown = || pieces.all().filter(|piece| piece.is == Is::Shown).map(|piece| piece.news.seq);
    let old: Vec<_> = shown().take(shown().count().saturating_sub(LAST_MAX)).collect();
    old.into_iter().for_each(|seq| _ = pieces.take(seq));
}
/// The oldest go until there are so many at most, or none can.
fn makes_room(pieces: &mut impl Pieces, most: usize) {
    while held(pieces.all()).count() > most && leaves_one_out(pieces) {}
}
/// The first that can goes, and `LeftOut` stands in the place of the first of them. `false`: none can.
fn leaves_one_out<P: Pieces>(pieces: &mut P) -> bool {
    let first = |pieces: &P, which: fn(&Piece) -> bool| pieces.all().find(|piece| piece.is == Is::Waits && which(piece)).map(|piece| piece.news.clone());
    let Some(gone) = first(pieces, |piece| !piece.never_goes()) else { return false };
    let before = first(pieces, |piece| matches!(piece.news.news, NewsItem::LeftOut(_)));
    let count = if let Some(News { news: NewsItem::LeftOut(it), .. }) = &before { it.count } else { Count::default() };
    pieces.take(gone.seq);
    let News { seq, at, quiet, .. } = before.unwrap_or_else(|| gone.clone());
    let news = NewsItem::LeftOut(LeftOutNews { count: count.plus(1) });
    pieces.put(News { seq, at, news, quiet: quiet.and(gone.quiet) }.into());
    true
}

/// What an answer to a `wait` says beside its news. `comes`: what it is for can still happen. `is_over`: something ended it, or nothing
/// can: else it lasted as long as it was allowed to, and says what there is all the same.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Says {
    pub running: Vec<TaskRow>,
    pub comes: bool,
    pub is_over: bool,
}
impl Says {
    /// An answer as long as it can be without anything in it.
    fn room(room: usize) -> Room {
        let empty = WaitReply { news: vec![], running: vec![], last: Some(vec![]), timed_out: Some(true), more: Some(true), more_running: Some(u32::MAX) };
        Room(room.saturating_sub(bytes(&empty)))
    }
    /// The news come first, but for a quarter of the room, which is for what runs.
    fn room_for_news(&self, room: usize) -> usize {
        let Room(room) = Self::room(room);
        room - self.running.iter().map(bytes).sum::<usize>().min(room / 4)
    }
    /// **All of the answer has at most so many bytes, as it is sent.** Of what runs there are whole rows, and how many more there are.
    pub fn with(self, news: Vec<News>, last: Option<Vec<News>>, more: bool, room: usize) -> WaitReply {
        let mut room = Self::room(room);
        let _ = news.iter().chain(last.iter().flatten()).all(|it| room.takes(it));
        let all = self.running.len();
        let running: Vec<_> = self.running.into_iter().take_while(|task| room.takes(task)).collect();
        let more_running = u32::try_from(all - running.len()).ok().filter(|more| *more > 0);
        let flag = |it: bool| it.then_some(true);
        WaitReply { news, running, last, timed_out: flag(!self.is_over), more: flag(more), more_running }
    }
}
/// The newest of what it was shown that there is room for, the oldest of them first.
fn last_shown(pieces: &impl Pieces, room: usize) -> Vec<News> {
    let mut left = Room(room);
    let shown = pieces.all().rev().filter(|piece| piece.is == Is::Shown);
    let mut last: Vec<_> = shown.take_while(|piece| left.takes(&piece.news)).map(|piece| piece.news.clone()).collect();
    last.reverse();
    last
}

/// So many bytes are left.
struct Room(usize);
impl Room {
    /// Whether it still goes in. Once something doesn't, nothing does any more.
    fn takes(&mut self, it: &impl Serialize) -> bool {
        let left = self.0.checked_sub(bytes(it));
        self.0 = left.unwrap_or_default();
        left.is_some()
    }
}
/// As it is sent, with every escape, and the comma behind it.
pub fn bytes(it: &impl Serialize) -> usize {
    serde_json::to_vec(it).expect("it is JSON").len() + 1
}
