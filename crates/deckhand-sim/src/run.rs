//! One run: a core in the made-up world, the people at its links, and the book: what each asked, what that does, and what
//! they were told. The book is judged by the world, never by the core.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_core::{
    engine::testing::{Desk, Ends, Someone, rights},
    probe,
};
use deckhand_protocol::{
    command::{
        Command,
        desk::{RequestOutcome, RequestOutcomeReply},
    },
    error::ErrorCode,
    id::RequestId,
    message::{CoreMessage, Final, Finally, Finished, ResultMessage, Said},
    policy::{Level, Reach},
    view::{ViewName, Views},
};
use serde_json::Value;

use crate::lane::{Dice, Does};

struct Asked {
    id: RequestId,
    who: usize,
    does: Vec<Does>,
    end: Option<Final>,
}

pub struct Run {
    pub desk: Desk,
    people: Vec<Someone>,
    book: Vec<Asked>,
    dies: Option<Ends>,
    /// How much of the world's list was looked at.
    looked: usize,
    pub reached: BTreeMap<&'static str, u64>,
}

impl Run {
    pub fn new() -> Self {
        let mut desk = Desk::new();
        let mut people = vec![desk.window(), desk.agent_with(1, rights(Level::Free, Some(Reach::AllLocal))), desk.agent(2, Level::Free)];
        desk.watch(&mut people[1], &[ViewName::Notifications]);
        // (so that the drive has everybody's token)
        desk.does(|cx| probe::does(cx, "begin first"));
        desk.works("first");
        Self { desk, people, book: vec![], dies: None, looked: 0, reached: BTreeMap::new() }
    }

    // ---- for a lane
    pub fn reached(&mut self, what: &'static str) {
        *self.reached.entry(what).or_default() += 1;
    }
    pub fn somebody(&self, dice: &mut Dice) -> Option<usize> {
        dice.one_of(0..self.people.len())
    }
    pub fn next_request(&self) -> usize {
        self.book.len()
    }
    pub fn asks(&mut self, who: usize, command: impl Into<Command>, does: Vec<Does>) {
        let id = self.desk.asks(&mut self.people[who], command);
        self.book.push(Asked { id, who, does, end: None });
    }
    /// Whoever has this view, and what they see.
    pub fn who_see(&self, view: ViewName) -> Vec<(usize, &Views)> {
        self.people.iter().enumerate().filter(|(_, it)| it.watches.contains(&view)).map(|(who, it)| (who, it.views.views())).collect()
    }
    /// What the store has under this key, as JSON.
    pub fn row(&self, table: &str, key: &str) -> Option<String> {
        self.desk.there.0.borrow().store.get(&(table.into(), key.into())).cloned()
    }
    pub fn rows(&self, table: &str) -> BTreeMap<String, Value> {
        let world = self.desk.there.0.borrow();
        world.store.iter().filter(|((of, _), _)| of == table).map(|((_, key), row)| (key.clone(), serde_json::from_str(row).expect("a row is JSON"))).collect()
    }
    /// The core ends once so many more things have left it.
    pub fn dies(&mut self, how: Ends, in_so_many: u64) {
        self.dies = Some(how);
        self.desk.there.0.borrow_mut().lives = Some(in_so_many);
    }
    /// The next one begins. Nobody has heard what was on its way. They come back, and ask what became of what they asked.
    fn restart(&mut self) {
        self.what_left();
        self.desk.restart(self.dies.take().expect("it was to die"));
        self.people.iter_mut().for_each(|it| self.desk.comes_back(it));
        (0..self.book.len()).filter(|n| self.book[*n].end.is_none()).collect::<Vec<_>>().into_iter().for_each(|n| self.asks_again(n));
    }

    // ---- the judge
    /// After every step: what has left, and what everybody was told.
    pub fn look(&mut self) {
        if self.desk.there.0.borrow().is_dead {
            return self.restart();
        }
        self.what_left();
        self.all_hear();
    }
    /// Whatever acts leaves once, and only from a store that says that its request runs and that the drive has.
    fn what_left(&mut self) {
        let world = self.desk.there.0.borrow();
        for left in &world.left[self.looked..] {
            let whose = self.book.iter().find(|asked| asked.does.iter().any(|does| matches!(does, Does::Leaves(what) if *what == left.what)));
            let Some(asked) = whose else { continue };
            assert!(left.is_on_drive && left.running.contains(&asked.id), "{} leaves, and the drive doesn't know that {} runs", left.what, asked.id);
            assert_eq!(world.left.iter().filter(|other| other.what == left.what).count(), 1, "{} leaves twice", left.what);
        }
        self.looked = world.left.len();
    }
    fn all_hear(&mut self) {
        for who in 0..self.people.len() {
            for message in self.desk.hears(&mut self.people[who]) {
                let (CoreMessage::Result(ResultMessage { id, result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { id, answer, .. })) = message else { continue };
                if let Some(n) = self.book.iter().position(|asked| asked.id == id) {
                    self.told(n, answer);
                }
            }
        }
    }
    /// Whoever hears *done* finds all of it. Whoever hears another reason than *nobody knows* finds nothing.
    fn told(&mut self, n: usize, end: Final) {
        let (there, did_something) = (self.is_there(n), self.did_something(n));
        let asked = &mut self.book[n];
        assert!(asked.end.is_none(), "{} has two ends: {:?} and {end:?}", asked.id, asked.end);
        match &end {
            Final::Ok(_) => assert!(there.iter().all(|it| *it), "{} is said to be done, and isn't: {:?} {there:?}", asked.id, asked.does),
            Final::Refused(it) if it.refusal.code() == ErrorCode::Interrupted => {}
            Final::Refused(it) => assert!(!did_something, "{} is refused with {}, and did something: {:?} {there:?}", asked.id, it.refusal.code(), asked.does),
        }
        asked.end = Some(end);
    }
    fn asks_again(&mut self, n: usize) {
        let (request, who, there) = (self.book[n].id, self.book[n].who, self.is_there(n));
        let id = self.desk.asks(&mut self.people[who], RequestOutcome { request });
        let said = self.desk.hears(&mut self.people[who]).into_iter().find_map(|message| match message {
            CoreMessage::Result(ResultMessage { id: of, result: Said::Final(Finally { answer }), .. }) if of == id => Some(answer),
            _ => None,
        });
        match said.expect("it is answered at once").read::<RequestOutcome>().expect("an outcome") {
            RequestOutcomeReply::NotRun(_) => {
                assert!(!self.did_something(n), "{request} never ran, they say, and did something: {:?} {there:?}", self.book[n].does);
                self.reached("it never ran");
            }
            RequestOutcomeReply::Done(_) => {
                assert!(there.iter().all(|it| *it), "{request} is said to be done, and isn't: {:?} {there:?}", self.book[n].does);
                self.reached("it was done");
            }
            RequestOutcomeReply::Unknown(_) => self.reached("nobody knows"),
            RequestOutcomeReply::Refused(_) => {}
            RequestOutcomeReply::Running(_) => panic!("{request} runs after the core was killed"),
        }
    }
    /// Whether something is there that only this request does.
    fn did_something(&self, n: usize) -> bool {
        self.book[n].does.iter().zip(self.is_there(n)).any(|(does, is_there)| is_there && !matches!(does, Does::Shared { .. }))
    }
    /// Which of the things that a request does are there now, as the world has them.
    fn is_there(&self, n: usize) -> Vec<bool> {
        let world = self.desk.there.0.borrow();
        let left: BTreeSet<_> = world.left.iter().map(|left| left.what.as_str()).collect();
        let is = |does: &Does| match does {
            Does::Leaves(what) => left.contains(what.as_str()),
            Does::Row { table, key, has } | Does::Shared { table, key, has } => world.store.get(&(table.to_string(), key.clone())).is_some_and(|row| row.contains(has)),
            Does::File { at, text } => world.files.get(at).is_some_and(|file| file == text.as_bytes()),
        };
        self.book[n].does.iter().map(is).collect()
    }
    /// The drive works again, whatever was begun ends, and everybody has heard all that they are owed.
    pub fn heals(&mut self) {
        self.desk.there.0.borrow_mut().trouble = None;
        self.desk.later(std::time::Duration::from_secs(5));
        while let Some(job) = self.any_job() {
            self.desk.works(&job);
            self.look();
        }
        for asked in &self.book {
            assert!(asked.end.is_some() || self.desk.there.0.borrow().was_killed, "{} never ends", asked.id);
        }
    }
    fn any_job(&self) -> Option<String> {
        self.desk.there.0.borrow().jobs.values().next().map(|job| format!("{job:?}"))
    }
}
