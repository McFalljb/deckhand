//! The user's own environment. A core begins with next to none, as launchd and systemd start it, so **it asks the user's login shell once,
//! and again when the user wants that** (`setup.refresh_shell_env`). Until the shell has answered nothing is started.
//!
//! | The shell | The first time | Later |
//! |---|---|---|
//! | says it whole, between two marks, and no more than counts | that, over what the core began with | the same, for what starts from then on |
//! | ends without a mark, as one does whose files `exec` another | it is asked once more, and reads only its login files | the same |
//! | takes too long, says too much, breaks off, or can't be run | what the core began with, and the usual folders that are there. `status` says why | nothing changes, and whoever asked is told why |
//!
//! **Each environment has a number.** A worker looks for a program with one, and it is only started with that very one (`Looks`): so a
//! program is never found by one `PATH` and started with another.
//!
//! No value of it is ever said: not in a log, a refusal or a view.

use std::{collections::BTreeMap, time::Duration};

use deckhand_protocol::{
    activity::Exit,
    command::desk::{Done, SetupRefreshShellEnv},
    environment::{is_claudes, is_ours},
    error::{ErrorCode, Refusal},
    text::Line,
};

use super::{Harnesses, looks_anew, node};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked,
        io::{
            BeganWith, Effect, Outside, Pool, Work,
            files::{Kind, Last},
        },
        on,
    },
    launch::{self, Env, For, Look, Looked, SYSTEMS_PATH, Spec, UsersOwn},
    model::{Model, place::Place},
};

/// One for the whole core.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Login {
    /// Which environment programs get now. 0: none yet.
    number: u64,
    /// How often the shell was asked, with the time that is at work.
    asked: u64,
    is_at_work: bool,
    /// Somebody wants to know it anew while it is at work: that time can have read their files before they changed them.
    once_more: bool,
    /// Why this environment isn't the shell's.
    why: Option<Line>,
}

// ---- what is taken, and from whom

/// Of a variable that both have, the shell's counts: there the user has set it on purpose. One that the shell doesn't say stays.
struct Rule {
    is: fn(&str) -> bool,
    /// As the shell says it.
    shell: bool,
    /// As this core began with it.
    began: Began,
}
#[derive(Clone, Copy, PartialEq)]
enum Began {
    Stays,
    /// Unless this Deckhand was started from inside Claude Code, and the shell has answered.
    UnlessNested,
    Goes,
}
/// The first one that is about a name counts. All else is the user's: a key too, and each `ANTHROPIC_…`, which others read as well.
const RULES: [Rule; 4] = [
    // Where the shell was just then, and how deep: nothing of the user's.
    Rule { is: |name| ["PWD", "OLDPWD", "SHLVL", "_"].contains(&name), shell: false, began: Began::Stays },
    // Who a program is for Deckhand, and what lets it in. Another Deckhand may have started that shell.
    Rule { is: is_ours, shell: false, began: Began::Goes },
    // Which Claude Code somebody runs in. One that is started with these takes itself for a child of that one, and doesn't save its chat.
    Rule { is: is_claudes, shell: false, began: Began::Goes },
    // The settings of Claude Code. It hands on those of the session that it is in, which aren't the user's for all. If they are, their
    // shell says them again.
    Rule { is: |name| name.starts_with("CLAUDE_"), shell: true, began: Began::UnlessNested },
];
/// Only Claude Code itself sets these. (An editor's terminal has others of its names, and there its settings are the user's.)
const NESTED: [&str; 3] = ["CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_SESSION_ID", "CLAUDE_PID"];

fn rule(name: &str) -> (bool, Began) {
    RULES.iter().find(|rule| (rule.is)(name)).map_or((true, Began::Stays), |rule| (rule.shell, rule.began))
}
/// What stays of what this core began with. `answers`: the shell has said its own, or is about to.
fn stays(began: &UsersOwn, answers: bool) -> UsersOwn {
    let is_nested = NESTED.iter().any(|name| began.contains_key(*name));
    let does = |name: &str| match rule(name).1 {
        Began::Stays => true,
        Began::UnlessNested => !(is_nested && answers),
        Began::Goes => false,
    };
    began.iter().filter(|(name, _)| does(name)).map(|(name, is)| (name.clone(), is.clone())).collect()
}
/// The `PATH` is in the order of a terminal, and then comes what only the other one has. If neither has any, it is the system's own.
pub(super) fn together(began: &UsersOwn, said: Option<UsersOwn>) -> UsersOwn {
    let mut all = stays(began, said.is_some());
    let mut said = said.unwrap_or_default();
    said.retain(|name, _| rule(name).0);
    let paths = [&said, &all].map(|from| from.get(PATH).cloned().unwrap_or_default());
    all.extend(said);
    let both = path(paths.iter().flat_map(|path| path.split(':')));
    all.insert(PATH.into(), if both.is_empty() { SYSTEMS_PATH.into() } else { both });
    all
}
const PATH: &str = "PATH";
fn path<'a>(folders: impl Iterator<Item = &'a str>) -> String {
    let mut all: Vec<&str> = vec![];
    for folder in folders {
        if !folder.is_empty() && !all.contains(&folder) {
            all.push(folder);
        }
    }
    all.join(":")
}
/// Nobody has set it: only the system's own folders are on it.
fn is_bare(path: &str) -> bool {
    path.split(':').all(|folder| folder.is_empty() || SYSTEMS_PATH.split(':').any(|it| it == folder))
}

// ---- asking the shell

/// Stands before what a shell is asked for, and after what has no end of its own. **Between two zeros:** no variable has one in it, so
/// none can say this in the middle of the answer, whatever is in it.
const MARK: &[u8] = b"\0__deckhand_asks_for_it__\0";
/// Has a shell say that. (One that prints which command it runs prints another text: here it is in two. `printf` does it, so that no
/// shell reads any of this in a way of its own, not fish, csh or nu either.)
pub(super) const SAYS_MARK: &str = r"printf '\000%s%s\000' __deckhand_asks _for_it__";
/// What stands before the next mark, and what behind it.
pub(super) fn at_mark(said: &[u8]) -> Option<(&[u8], &[u8])> {
    let at = said.windows(MARK.len()).position(|it| it == MARK)?;
    Some((&said[..at], &said[at + MARK.len()..]))
}

/// How it is asked.
#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    /// As in a terminal. Many set their `PATH` only there.
    Interactive,
    /// It reads only its login files.
    Login,
}
impl How {
    fn args(self) -> Vec<String> {
        let args: &[&str] = if self == Self::Interactive { &["-i", "-l", "-c"] } else { &["-l", "-c"] };
        args.iter().map(|arg| arg.to_string()).chain([format!("{SAYS_MARK}; /usr/bin/env -0; {SAYS_MARK}")]).collect()
    }
}
/// (The run is told apart by its number, in its `Step`.)
#[derive(Debug, PartialEq)]
struct Asks(Look);
impl Work for Asks {
    type Made = Answer;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(4);
    fn work(self, outside: &mut dyn Outside) -> Result<Answer, Refusal> {
        outside.look(&self.0).map(|said| read(&said))
    }
}
pub(super) enum Answer {
    Has(UsersOwn),
    /// It ended by itself, and never came to our command.
    NoMark,
    BrokenOff,
    /// More than counts. Whatever stands in the part that is there, nobody knows the rest.
    TooMuch,
}
/// (What its files print stands before the first mark, or behind the second.)
pub(super) fn read(said: &Looked) -> Answer {
    if said.cut {
        return Answer::TooMuch;
    }
    let Some((_, rest)) = at_mark(&said.out) else { return if let Exit::Code(_) = said.exit { Answer::NoMark } else { Answer::BrokenOff } };
    let Some((all, _)) = at_mark(rest) else { return Answer::BrokenOff };
    // `env -0` ends every record with NUL; trailing bytes before the closing mark (e.g. a DEBUG trap) cannot overwrite a variable.
    let Some(all) = all.strip_suffix(&[0]) else { return Answer::BrokenOff };
    // (a name or a value that isn't text can't be passed on)
    let all = all.split(|it| *it == 0).filter_map(|entry| str::from_utf8(entry).ok()?.split_once('=')).filter(|(name, _)| !name.is_empty());
    let all: UsersOwn = all.map(|(name, is)| (name.into(), is.into())).collect();
    // (whatever has none didn't come from `env`)
    if all.contains_key(PATH) { Answer::Has(all) } else { Answer::BrokenOff }
}

fn began(model: &Model) -> &UsersOwn {
    &model.engine.setup().began_with.0
}
/// The user's shell. `None`: nobody knows it, and then none is asked for anything.
pub(super) fn shell(model: &Model) -> Option<Place> {
    Place::new(began(model).get("SHELL")?).ok()
}
/// Which environment programs get now.
pub(super) fn number(model: &Model) -> u64 {
    model[Harnesses].login.get(&()).map_or(0, |login| login.number)
}
fn login<'a>(cx: &'a mut Cx<'_>) -> &'a mut Login {
    let table = &mut cx.model[Harnesses].login;
    if table.get(&()).is_none() {
        table.insert((), Login::default());
    }
    table.change(&()).expect("just now")
}

pub(super) fn start(cx: &mut Cx<'_>) {
    if !began(cx.model).is_empty() {
        let _ = begins(cx);
    }
}
/// Which time this is. An error: it is over already, and `fails` has seen to all but whoever calls this.
fn begins(cx: &mut Cx<'_>) -> Result<u64, Refusal> {
    let login = login(cx);
    assert!(!login.is_at_work, "one after the other");
    (login.asked, login.is_at_work, login.once_more) = (login.asked + 1, true, false);
    let run = login.asked;
    asks(cx, run, How::Interactive).map(|()| run)
}
fn asks(cx: &mut Cx<'_>, run: u64, how: How) -> Result<(), Refusal> {
    let begun = asking(cx, how).and_then(|look| cx.begin(on::work(Asks(look)), Asked { run, how }));
    begun.inspect_err(|why| fails(cx, run, why))
}
fn asking(cx: &Cx<'_>, how: How) -> Result<Look, Refusal> {
    let program = shell(cx.model).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Deckhand doesn't know which shell is yours."))?;
    let has = stays(began(cx.model), true);
    // (just that, as `For::Nobody` has it. For the user's programs Deckhand sets more, and the shell would say it as the user's)
    let env = Env { is_for: For::Nobody { path: None, passes: has.keys().cloned().collect() }, sets: BTreeMap::new() };
    launch::look_with(&has, Spec { program, args: how.args(), folder: cx.model.engine.setup().home.clone(), env })
}
#[derive(Debug, Clone, PartialEq)]
struct Asked {
    run: u64,
    how: How,
}
impl Step for Asked {
    type Came = Answer;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Answer, Refusal>) -> Outcome<Done> {
        let failed = |why: &str| Err(Refusal::new(ErrorCode::ProgramFailed, why));
        let came = match came {
            Ok(Answer::Has(said)) => Ok(said),
            Ok(Answer::NoMark) if self.how == How::Interactive => {
                let _ = asks(cx, self.run, How::Login);
                return Ok(Done {}.into());
            }
            Ok(Answer::NoMark) => failed("It ended without saying its environment."),
            Ok(Answer::BrokenOff) => failed("It broke off before it had said all of its environment."),
            Ok(Answer::TooMuch) => failed("It said more than Deckhand reads."),
            Err(why) if why.code() == ErrorCode::Timeout => Err(Refusal::new(ErrorCode::Timeout, format!("It took longer than {} seconds.", Asks::AT_MOST.as_secs()))),
            Err(why) => Err(why),
        };
        match came {
            Ok(said) => {
                // (its own: what this core began with can have more on it, and that isn't the user's doing)
                let is_bare = is_bare(&said[PATH]);
                let users = together(began(cx.model), Some(said));
                has(cx, self.run, users, is_bare, None);
            }
            Err(why) => fails(cx, self.run, &why),
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Asked {}

/// **That is no empty answer:** what programs have now stays. Only if they have nothing yet they get what this core began with.
fn fails(cx: &mut Cx<'_>, run: u64, why: &Refusal) {
    let name = shell(cx.model).map_or("Your login shell".into(), |shell| format!("Your login shell ({})", shell.name()));
    let why = format!("{name} didn't say your environment. {}", why.message());
    if number(cx.model) == 0 {
        let users = together(began(cx.model), None);
        has(cx, run, users, true, Some(Line::cleaned(&format!("{why} Programs get what Deckhand was started with."))));
    } else {
        ends(cx, run, &Err(Refusal::new(ErrorCode::ProgramFailed, format!("{why} Programs get what they got before."))));
    }
}
/// `is_bare`: the shell has set no `PATH`, or didn't say it. Then it gets the usual folders that are there, behind what is on it.
fn has(cx: &mut Cx<'_>, run: u64, users: UsersOwn, is_bare: bool, why: Option<Line>) {
    if !is_bare {
        return gets(cx, run, users, why);
    }
    let said = &users[PATH];
    let on: Vec<_> = said.split(':').filter_map(|folder| Place::new(folder).ok()).collect();
    let usual = node::USUAL.iter().flat_map(|it| it.places(&cx.model.engine.setup().home, |name| users.get(name).map(|is| &**is))).filter(|it| !on.contains(it)).collect();
    let step = Adds { run, users: BeganWith(users), why };
    if cx.begin(on::work(AreThere(usual)), step.clone()).is_err() {
        gets(cx, run, step.users.0, step.why);
    }
}
#[derive(Debug, PartialEq)]
struct AreThere(Vec<Place>);
impl Work for AreThere {
    type Made = Vec<Place>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(4);
    fn work(self, outside: &mut dyn Outside) -> Result<Vec<Place>, Refusal> {
        let mut is_there = |it: &Place| outside.files().at(it, Last::Followed).is_ok_and(|found| found.is.is_some_and(|it| it.kind == Kind::Folder));
        Ok(self.0.into_iter().filter(|it| is_there(it)).collect())
    }
}
/// (`BeganWith` doesn't print it.)
#[derive(Debug, Clone, PartialEq)]
struct Adds {
    run: u64,
    users: BeganWith,
    why: Option<Line>,
}
impl Step for Adds {
    type Came = Vec<Place>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<Place>, Refusal>) -> Outcome<Done> {
        let mut users = self.users.0;
        // (a disk that doesn't answer has none for anybody)
        let more: Vec<String> = came.unwrap_or_default().into_iter().map(String::from).collect();
        let all = path(users[PATH].split(':').chain(more.iter().map(|it| &**it)));
        users.insert(PATH.into(), all);
        gets(cx, self.run, users, self.why);
        Ok(Done {}.into())
    }
}
impl Unasked for Adds {}
/// From now on programs get this one, whole. What runs keeps its own.
fn gets(cx: &mut Cx<'_>, run: u64, users: UsersOwn, why: Option<Line>) {
    launch::users_environment(cx, users);
    let login = login(cx);
    login.number += 1;
    login.why = why;
    looks_anew(cx);
    ends(cx, run, &Ok(()));
}
fn ends(cx: &mut Cx<'_>, run: u64, came: &Result<(), Refusal>) {
    let login = login(cx);
    assert!(login.is_at_work && login.asked == run, "this time is over already");
    login.is_at_work = false;
    let is_once_more = login.once_more;
    cx.end_of(&end(run), came);
    if is_once_more {
        let _ = begins(cx);
    }
}
fn end(run: u64) -> String {
    format!("asking the login shell, time {run}")
}

/// Why programs don't get what the user's shell has.
pub(super) fn why(model: &Model) -> Option<Line> {
    model[Harnesses].login.get(&())?.why.clone()
}
pub(super) fn check(model: &Model) {
    let Some(login) = model[Harnesses].login.get(&()) else { return };
    assert!(!login.once_more || login.is_at_work, "somebody waits for the shell, and nobody asks it");
    assert!(login.number <= login.asked, "an environment came from nowhere");
    assert_eq!(launch::users_have(model, PATH).is_some(), login.number > 0, "it has a number from the moment programs get it");
}

impl Handle<Harnesses> for SetupRefreshShellEnv {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if began(cx.model).is_empty() {
            return Err(Refusal::new(ErrorCode::Unsupported, "Deckhand doesn't know which shell is yours."));
        }
        let login = login(cx);
        let run = if login.is_at_work {
            login.once_more = true;
            login.asked + 1
        } else {
            begins(cx)?
        };
        cx.wait(on::end_of::<()>(&end(run), WAIT), Refreshed)
    }
}
/// (It can be behind another one, and each can be asked twice and look for folders.)
const WAIT: Duration = Duration::from_secs(60);
#[derive(Debug, Clone, PartialEq)]
struct Refreshed;
impl Step for Refreshed {
    type Came = ();
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        Ok(Done {}.into())
    }
}
