//! The book: what each request does, what the world saw of it, and what whoever asked was told. It is judged by the world,
//! never by the core.

use std::{collections::VecDeque, fmt};

use deckhand_core::engine::testing::World;
use deckhand_protocol::{
    command::{Command, desk::RequestOutcomeReply},
    error::ErrorCode,
    id::RequestId,
    message::Final,
};
use serde_json::Value;

use crate::lane::{Does, What, json};

pub struct Asked {
    pub id: RequestId,
    pub who: usize,
    pub command: Command,
    pub does: Vec<Does>,
    /// Which of these have begun, and which have come through. What has stays so, until a store is lost.
    begun: Vec<bool>,
    made: Vec<bool>,
    /// Why the core may refuse it whenever it is sent; at first, before anything is done; and as the run brought it about.
    always: Vec<ErrorCode>,
    at_first: Vec<ErrorCode>,
    pub reasons: Vec<ErrorCode>,
    /// What whoever does the work may say of it, whatever was done by then.
    pub says: Vec<ErrorCode>,
    /// The words of each question that the user said yes to.
    pub agreed: Vec<String>,
    /// When it was asked, or something of it last left or came.
    pub since: u64,
    /// How much had left the core when it was over, or nobody wanted it any more. Nothing of it leaves after that.
    pub stopped: Option<usize>,
    pub end: Option<Final>,
    /// What they heard of it later, if they had no end by then.
    after: Option<RequestOutcomeReply>,
    /// Each time that it was sent and has had no `result` yet: whether it had done something by then.
    sent: VecDeque<bool>,
    /// It had a `result` that wasn't the end, and its `finished` comes.
    is_pending: bool,
    /// It was refused so, with nothing done, before it was sent again.
    before: Option<Final>,
    /// Its client said that it has the answer, or won't come for it: the core needn't know of it any more.
    pub forgotten: bool,
    /// The core was killed since it was sent.
    pub killed: bool,
    /// The store may lack something since.
    lacks: bool,
    /// The disk was full since it was sent, so the store may not have what became of it.
    had_no_room: bool,
}
impl fmt::Display for Asked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = if let Command::TerminalSendText(it) = &self.command { it.text.as_str() } else { self.command.name().as_str() };
        write!(f, "{} ({text})", self.id)
    }
}
fn code(end: &Final) -> Option<ErrorCode> {
    if let Final::Refused(it) = end { Some(it.refusal.code()) } else { None }
}

impl Asked {
    pub fn new(id: RequestId, who: usize, command: Command, does: Vec<Does>, (at_first, reasons): (Vec<ErrorCode>, Vec<ErrorCode>), since: u64) -> Self {
        let none = vec![false; does.len()];
        let (always, says, agreed, stopped, end, after, before) = Default::default();
        let (is_pending, forgotten, killed, lacks) = Default::default();
        let had_no_room = reasons.contains(&ErrorCode::DiskFull);
        let sent = VecDeque::from([false]);
        Self {
            id,
            who,
            command,
            begun: none.clone(),
            made: none,
            does,
            always,
            at_first,
            reasons,
            says,
            agreed,
            since,
            stopped,
            end,
            after,
            sent,
            is_pending,
            before,
            forgotten,
            killed,
            lacks,
            had_no_room,
        }
    }
    pub fn is_over(&self) -> bool {
        self.end.is_some() || self.after.is_some()
    }
    /// For a lane: whenever it is sent, this can be why it is refused.
    pub fn because(&mut self, code: ErrorCode) {
        self.always.push(code);
    }
    /// The run has brought about that it can be refused with this. If it is sent again after its end, that is over.
    pub fn may_be(&mut self, code: ErrorCode) {
        if !self.reasons.contains(&code) {
            self.reasons.push(code);
        }
    }
    /// That is over, and they have heard all that came of it: it wasn't refused with this.
    pub fn is_not(&mut self, code: ErrorCode) {
        if !self.is_over() && self.sent.is_empty() {
            self.reasons.retain(|it| *it != code);
        }
    }
    pub fn has_no_room(&mut self) {
        self.had_no_room = true;
    }
    /// Something was done that only this request does.
    pub fn did(&self) -> bool {
        self.does.iter().zip(&self.begun).any(|(does, begun)| *begun && !matches!(does.what, What::Looks(_) | What::Row { shared: true, .. }))
    }
    /// The same, or what comes next acts: the store has to know of it before it leaves.
    fn may_have_begun(&self) -> bool {
        let next = self.does.iter().zip(&self.made).find(|(_, made)| !**made);
        self.did() || next.is_some_and(|(does, _)| matches!(does.what, What::Acts(_) | What::Runs(_) | What::File { .. }))
    }
    fn is_made(&self) -> bool {
        self.does.iter().zip(&self.made).all(|(does, made)| *made || !does.must)
    }
    /// It can be done again, and answer something else: nothing says that it was here.
    fn leaves_nothing(&self) -> bool {
        self.does.iter().all(|does| matches!(does.what, What::Looks(_) | What::Nothing | What::Row { shared: true, .. }))
    }
    /// The last thing that it does is in the store, and so is its end: that was one commit. (Unless somebody can say no after it.)
    fn is_stored(&self) -> bool {
        let last = self.does.last().expect("`asks` has seen to that");
        self.is_made() && self.says.is_empty() && last.must && matches!(last.what, What::Row { shared: false, .. })
    }
    /// Whether something of it is on its way in the world, or could be: then its time can run out.
    pub fn waits(&self, is_there: impl Fn(&str) -> bool, places_are_full: bool) -> bool {
        let of = self.does.iter().zip(self.begun.iter().zip(&self.made));
        of.into_iter().any(|(does, (begun, made))| match &does.what {
            What::Acts(what) | What::Looks(what) => {
                if *begun {
                    is_there(what)
                } else {
                    !made && places_are_full
                }
            }
            What::Runs(_) => *begun && !made,
            What::File { at, .. } => {
                if *begun {
                    is_there(&a_save(at))
                } else {
                    places_are_full
                }
            }
            What::Row { .. } | What::Nothing => false,
        })
    }

    // ---- what the world sees
    /// Which of the things that it does this is.
    pub fn claims(&self, left: &str) -> Option<usize> {
        self.does.iter().position(|does| does.is(left))
    }
    /// It leaves the core. What a request does is done one after the other, each after a yes to what it would lose.
    pub fn begins(&mut self, nth: usize, world: &World) {
        self.come_before(nth);
        self.is_agreed(nth, world);
        (self.begun[nth], self.since) = (true, world.now);
    }
    fn come_before(&self, nth: usize) {
        let before = self.does[..nth].iter().zip(&self.made).find(|(does, made)| !**made && does.must && !matches!(does.what, What::Row { .. }));
        assert!(before.is_none(), "{self}: {:?} comes before {:?} is over", self.does[nth].what, before.map(|(does, _)| &does.what));
    }
    fn is_agreed(&self, nth: usize, world: &World) {
        let Some((table, key)) = &self.does[nth].loses else { return };
        let Some(lost) = world.store.get(&(table.to_string(), key.clone())) else { return };
        let lost: Value = serde_json::from_str(lost).expect("a row is JSON");
        let lost = lost.as_str().map_or(lost.to_string(), String::from);
        assert!(self.agreed.iter().any(|words| words.contains(&lost)), "{self}: {:?} would lose {lost}, and the user agreed to {:?}", self.does[nth].what, self.agreed);
    }
    /// Something that had left has come to its end. `through`: all of it was done.
    pub fn ends(&mut self, what: &str, through: bool, in_time: bool, now: u64) {
        let Some(nth) = self.claims(what) else { return };
        if !matches!(self.does[nth].what, What::File { .. }) {
            self.made[nth] = through;
        }
        self.since = now;
        // (an end that they haven't heard yet can be of the time before)
        if in_time && self.sent.is_empty() {
            self.reasons.retain(|code| *code != ErrorCode::Timeout);
        }
    }
    /// What of it is stored, saved or running by now.
    pub fn sees(&mut self, world: &World) {
        for nth in 0..self.does.len() {
            if !self.made[nth] && self.does[nth].is_in(world) {
                if !matches!(self.does[nth].what, What::Row { shared: true, .. }) {
                    self.come_before(nth);
                    self.is_agreed(nth, world);
                }
                (self.begun[nth], self.made[nth]) = (true, true);
            }
        }
    }
    /// The store is an older one now.
    pub fn loses(&mut self, world: &World) {
        (self.lacks, self.killed) = (true, true);
        for (nth, does) in self.does.iter().enumerate() {
            if matches!(does.what, What::Row { .. }) {
                (self.begun[nth], self.made[nth]) = (does.is_in(world), does.is_in(world));
            }
        }
    }

    // ---- what they hear
    /// Each time that it is sent it has one `result`, unless it runs already. Nothing: that wasn't the end.
    pub fn result(&mut self, end: Option<Final>, left: usize) {
        assert!(self.sent.pop_front().is_some(), "{self} has one result too many: {end:?} after {:?}", self.end);
        match end {
            None => self.is_pending = true,
            Some(end) => self.told(end, left),
        }
    }
    /// If that wasn't the end, one `finished` follows, however often it was sent meanwhile.
    pub fn finished(&mut self, end: Final, left: usize) {
        assert!(std::mem::take(&mut self.is_pending), "{self} has one end too many: {end:?} after {:?}", self.end);
        self.told(end, left);
    }
    fn told(&mut self, end: Final, left: usize) {
        let unsure = self.forgotten || self.lacks || self.killed;
        // (it can have been sent again before this was heard, and that may have begun it anew)
        let did = self.did() && self.sent.front() != Some(&false);
        let came_to_nothing = !did && code(&end).is_some_and(|code| code != ErrorCode::Interrupted);
        match (&self.end, &self.after) {
            (Some(before), _) => {
                let same = json(before) == json(&end) || self.leaves_nothing() && matches!((before, &end), (Final::Ok(_), Final::Ok(_))) || code(before) == Some(ErrorCode::Interrupted) && self.killed;
                assert!(same || unsure && matches!(code(&end), Some(ErrorCode::Interrupted | ErrorCode::AlreadyDone)), "{self} was told {before:?}, and then {end:?}");
                return;
            }
            (None, Some(before)) => {
                let same = match before {
                    RequestOutcomeReply::Done(_) => matches!(end, Final::Ok(_)),
                    RequestOutcomeReply::Refused(it) => code(&end) == Some(it.refusal.code()),
                    RequestOutcomeReply::Unknown(_) => true,
                    RequestOutcomeReply::NotRun(_) | RequestOutcomeReply::Running(_) => false,
                };
                assert!(same || unsure && matches!(code(&end), Some(ErrorCode::Interrupted | ErrorCode::AlreadyDone)), "{self} was said to be {before:?}, and then came {end:?}");
            }
            (None, None) if self.before.as_ref().is_some_and(|before| json(before) == json(&end)) => {}
            (None, None) => match code(&end) {
                None => assert!(self.is_made(), "{self} is said to be done, and isn't: {:?} {:?}", self.does, self.made),
                Some(code) => self.refused(code, did),
            },
        }
        if came_to_nothing && !self.sent.is_empty() {
            (self.before, self.after, self.stopped) = (Some(end), None, None);
            return;
        }
        self.end = Some(end);
        self.stopped.get_or_insert(left);
    }
    /// A refusal has a reason that the run gave. Unless somebody says it in their own words, nothing was done then.
    fn refused(&self, code: ErrorCode, did: bool) {
        let has_reason = [&self.always, &self.at_first, &self.reasons].iter().any(|all| all.contains(&code));
        if self.says.contains(&code) {
            return;
        }
        match code {
            ErrorCode::Interrupted => {
                let unsure = self.forgotten || self.lacks;
                assert!(self.did() || self.killed && self.may_have_begun() || unsure, "{self} is interrupted, and did nothing");
                assert!(!self.is_stored() || unsure || self.had_no_room, "{self} is interrupted, and all of it is stored");
                assert!(self.killed || !self.always.is_empty() || !self.reasons.is_empty() || unsure, "{self} is interrupted, and nobody gave a reason");
            }
            // (nobody sends it again after that)
            ErrorCode::Cancelled | ErrorCode::Declined => assert!(has_reason, "{self} is {code}, and nobody said so"),
            _ => {
                assert!(!did, "{self} is refused with {code}, and did something: {:?} {:?}", self.does, self.begun);
                assert!(has_reason, "{self} is refused with {code}, and there is no reason for that, only {:?}", self.reasons);
            }
        }
    }
    /// The answer to *what became of it?*, in a word.
    pub fn is(&mut self, said: RequestOutcomeReply, left: usize) -> &'static str {
        use RequestOutcomeReply as R;
        let was_interrupted = self.end.as_ref().is_some_and(|end| code(end) == Some(ErrorCode::Interrupted));
        let word = match &said {
            R::Running(_) => {
                assert!(!self.killed && self.end.is_none(), "{self} is said to run still, after its end or after the core's: {:?}", self.end);
                return "it still runs";
            }
            R::NotRun(_) => {
                assert!(!self.did(), "{self} never ran, they say, and did something: {:?} {:?}", self.does, self.begun);
                // (whoever acknowledged it and asks again hears that nobody knows. A full disk can lose that it was let go.
                // And one that found all as it should be is done, and leaves nothing behind: it can be sent again.)
                assert!((!was_interrupted || self.forgotten) && (self.leaves_nothing() || !matches!(self.end, Some(Final::Ok(_)))), "{self} never ran, they say, and was told {:?}", self.end);
                "it never ran"
            }
            R::Done(_) => {
                assert!(self.is_made(), "{self} is said to be done, and isn't: {:?} {:?}", self.does, self.made);
                assert!(self.end.is_none() || matches!(self.end, Some(Final::Ok(_))) || was_interrupted && self.killed, "{self} is said to be done, and was told {:?}", self.end);
                "it was done"
            }
            R::Refused(it) => {
                match &self.end {
                    None if self.before.as_ref().and_then(code) == Some(it.refusal.code()) => {}
                    None => self.refused(it.refusal.code(), self.did()),
                    Some(end) => assert!(code(end) == Some(it.refusal.code()) || was_interrupted && self.killed, "{self} is said to be refused with {}, and was told {end:?}", it.refusal.code()),
                }
                "it was refused"
            }
            R::Unknown(_) => {
                // (an end that a full disk had no room for)
                let was_owed = self.killed && self.had_no_room;
                let unsure = was_interrupted || self.forgotten || self.lacks || was_owed;
                assert!(self.may_have_begun() || unsure, "nobody knows what became of {self}, and there is no reason for that");
                assert!(!self.is_stored() || unsure, "nobody knows what became of {self}, and all of it is stored");
                "nobody knows"
            }
        };
        self.is_pending = false;
        self.stopped.get_or_insert(left);
        if self.end.is_none() && self.after.is_none() {
            self.after = Some(said);
        }
        word
    }
    /// It is sent a second time. If nothing was done, that is as if it were the first. `is_up_to_date`: they have heard all.
    pub fn again(&mut self, is_up_to_date: bool, (at_first, reasons): (Vec<ErrorCode>, Vec<ErrorCode>), now: u64) {
        let never = matches!(self.after, Some(RequestOutcomeReply::NotRun(_)));
        let refused = !self.did() && self.end.as_ref().and_then(code).is_some_and(|code| code != ErrorCode::Interrupted);
        // (a full disk can keep the core from storing that it forgot somebody, and the next one knows better)
        let nobody_knew = !self.did() && matches!(self.after, Some(RequestOutcomeReply::Unknown(_)));
        self.forgotten |= nobody_knew;
        if never || refused || nobody_knew {
            self.before = self.end.take();
            self.had_no_room = reasons.contains(&ErrorCode::DiskFull);
            (self.after, self.stopped, self.killed, self.at_first, self.reasons, self.since) = (None, None, false, at_first, reasons, now);
            self.agreed.clear();
            // (at most it had looked)
            (self.begun, self.made) = (vec![false; self.does.len()], vec![false; self.does.len()]);
        }
        // (while it runs it has no other result. If they haven't heard all, it can be over, and this begins it anew.)
        if !(self.is_pending && is_up_to_date) {
            self.sent.push_back(self.did());
        }
        if !is_up_to_date {
            self.stopped = None;
        }
    }
    /// The answers that were on their way are lost with the core.
    pub fn outlives_core(&mut self) {
        self.sent.clear();
        (self.is_pending, self.killed) = (false, true);
    }
    /// How it stands, without its name: for the count of different situations.
    pub fn shape(&self) -> impl Iterator<Item = u8> {
        let flags = self.begun.iter().chain(&self.made).map(|it| u8::from(*it));
        let whole = [self.end.is_some(), self.after.is_some(), self.stopped.is_some(), self.killed, self.lacks, self.forgotten, !self.agreed.is_empty()].map(u8::from);
        flags.chain(whole).chain([self.does.len() as u8, self.reasons.len() as u8]).collect::<Vec<_>>().into_iter()
    }
}

fn a_save(at: &str) -> String {
    format!("Save(Place(…/{}))", at.rsplit('/').next().expect("a name"))
}
impl Does {
    pub fn is(&self, left: &str) -> bool {
        match &self.what {
            What::Acts(what) | What::Looks(what) => what == left,
            What::Runs(whose) => *left == format!("Spawn({whose})"),
            What::File { at, .. } => a_save(at) == left,
            What::Row { .. } | What::Nothing => false,
        }
    }
    /// Whether the store, the files or the holder have it.
    fn is_in(&self, world: &World) -> bool {
        match &self.what {
            What::Acts(_) | What::Looks(_) | What::Nothing => false,
            What::Runs(whose) => world.holder.ran.iter().any(|it| it.launch.argv.last() == Some(whose)),
            What::File { at, text } => world.files.get(at).is_some_and(|file| file == text.as_bytes()),
            // (what others can take away is as it should be then, too)
            What::Row { table, key, has, shared } => match world.store.get(&(table.to_string(), key.clone())) {
                Some(row) => fits(&serde_json::from_str(row).expect("a row is JSON"), has),
                None => *shared,
            },
        }
    }
}
/// Whether a row has all these fields, or is just this.
fn fits(row: &Value, has: &Value) -> bool {
    match has {
        Value::Object(fields) => fields.iter().all(|(name, value)| row.get(name) == Some(value)),
        Value::Null => true,
        other => row == other,
    }
}
