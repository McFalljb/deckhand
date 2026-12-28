//! Where a harness's program is. **It is never run to find that out:** files are looked at, and the login shell is asked where it has it.
//!
//! | In this order | |
//! |---|---|
//! | the user's `PATH` | as in their terminal |
//! | the harness's own folders | `Installs::folders`: its own installer puts it there |
//! | nvm's and fnm's | `node::VERSIONS`: no `PATH` names them before somebody has used them |
//! | what the login shell says | `command -v`, once after each `anew` and `again`, and only if it is nowhere else |
//!
//! **Only who has looked everywhere says that it isn't there.** If something can't be looked at, or the shell doesn't answer, the last
//! certain answer stays, with its time, and the next try comes after 15 s, then after twice as long each time, up to 5 minutes.
//!
//! What is found here is for whoever shows it. Whoever starts one looks once more (`now`), and takes that very file. **If that comes to
//! nothing they call `again`:** what was found on the disk can be gone, and the shell was never asked then.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::desk::Done,
    error::Refusal,
    text::{HarnessId, Line, Wall},
    view::{StartRow, StartState},
};

use super::{
    Harness, Harnesses, Program, Sought,
    adapter::{self, Facts, id},
    install,
    login::{self, SAYS_MARK},
    manifest,
    node::{self, Folder, Keeps},
    start::said as written,
};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Found, Kind, Last},
        },
        on,
    },
    launch::{self, Env, For, Look, Looked as Said, Spec, not_now},
    model::{Model, place::Place},
};

/// Where it can be, by one environment.
#[derive(Debug, Clone, PartialEq)]
pub struct Places {
    /// Which one: see `login`.
    env: u64,
    all: Vec<(Keeps, Place)>,
}
impl Places {
    pub(super) fn programs(&self) -> impl Iterator<Item = &Place> {
        self.all.iter().filter_map(|(keeps, folder)| (*keeps == Keeps::Programs).then_some(folder))
    }
    pub(super) fn of(model: &Model, facts: &Facts) -> Result<Self, Refusal> {
        let home = model.engine.home().ok_or_else(|| not_now("Deckhand doesn't know your home folder."))?;
        let path = launch::users_have(model, "PATH").ok_or_else(|| not_now("Deckhand doesn't know the environment of your shell yet."))?;
        Ok(Self::by(login::number(model), path, home, |name| launch::users_have(model, name), facts))
    }
    /// `has`: what else the user has under a name.
    pub(super) fn by<'a>(env: u64, path: &str, home: &Place, has: impl Fn(&str) -> Option<&'a str>, facts: &Facts) -> Self {
        // (a folder that isn't a whole path is another one for each program)
        let path = path.split(':').filter_map(|folder| Some((Keeps::Programs, Place::new(folder).ok()?)));
        let of = |it: &'static Folder| it.places(home, &has).into_iter().map(|at| (it.keeps, at));
        // A placed Antigravity binary survives a crash before any other record of the install.
        let local = (facts.program == "agy").then(|| home.inside(".local/bin")).flatten().map(|at| (Keeps::Programs, at));
        Self { env, all: path.chain(facts.installs.folders.iter().flat_map(of)).chain(local).chain(node::VERSIONS.iter().flat_map(of)).collect() }
    }
}
/// What the login shell says of a program.
#[derive(Debug, Clone, PartialEq)]
pub enum Shell {
    /// Nothing yet, or nothing that can be understood. While something is found on the disk nobody asks it.
    Unclear,
    /// It has none, or can't be asked.
    HasNone,
    Has(Place),
}

/// Looks for it on the disk. `NotThere`: every place was looked at.
fn on_disk(files: &mut dyn Files, places: &Places, facts: &Facts, shell: &Shell) -> Sought {
    let mut trouble = None;
    for (keeps, root) in &places.all {
        let (folders, whole) = keeps.folders(files, root);
        for folder in folders {
            match folder.inside(facts.program).map(|at| program(files, facts, &at)) {
                Some(Ok(Some(found))) => return Sought::There(found),
                Some(Err(why)) => trouble = Some(why),
                Some(Ok(None)) | None => {}
            }
        }
        trouble = whole.err().or(trouble);
    }
    if let Shell::Has(at) = shell {
        match program(files, facts, at) {
            Ok(Some(found)) => return Sought::There(found),
            Ok(None) => {}
            Err(why) => trouble = Some(why),
        }
    }
    trouble.map_or(Sought::NotThere, |why| Sought::Unsure(not_now(&format!("Deckhand couldn't look everywhere for {}. {}", facts.name, why.message()))))
}
/// The program at this place, if there is one.
fn program(files: &mut dyn Files, facts: &Facts, at: &Place) -> Result<Option<Program>, Refusal> {
    let Some((at, found)) = stands(&mut |at| files.at(at, Last::Followed), at)? else { return Ok(None) };
    let is = found.is.filter(|it| it.kind == Kind::File && it.mode & 0o111 != 0);
    Ok(is.map(|is| Program { at, is: is.id, version: manifest::release(files, facts.installs, &found.real) }))
}
/// What is there, and its place with the folder as that really is. **The folder comes first, and then what is in that very one:** fnm has
/// a link for each shell, which goes with it and leads to another version at any moment. So both are always of one.
pub(super) fn stands(looks: &mut dyn FnMut(&Place) -> Result<Found, Refusal>, at: &Place) -> Result<Option<(Place, Found)>, Refusal> {
    let mut is = |at: &Place| match looks(at) {
        Err(why) if node::is_nothing(&why) => Ok(None),
        found => found.map(|found| Some(found).filter(|found| found.is.is_some())),
    };
    let Some(folder) = at.folder().map(|folder| is(&folder)).transpose()?.flatten() else { return Ok(None) };
    let Some(at) = folder.real.inside(at.name()) else { return Ok(None) };
    Ok(is(&at)?.map(|found| (at, found)))
}
/// For whoever starts one.
pub(super) fn now(files: &mut dyn Files, places: &Places, facts: &Facts, shell: &Shell) -> Sought {
    match on_disk(files, places, facts, shell) {
        Sought::NotThere if *shell == Shell::Unclear => Sought::Unsure(not_now(&format!("Deckhand is still asking your login shell where {} is. Try again in a moment.", facts.name))),
        sought => sought,
    }
}

// ---- what is known of each

#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    /// The last answer that was certain.
    last: Option<(Option<Program>, Wall)>,
    offer: Option<install::Offer>,
    now: Now,
    shell: Shell,
    /// Whoever was sent before the last `anew` says nothing any more.
    round: u64,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Now {
    AtIt,
    Certain,
    /// Nobody could tell. `waited`: before the next try, which comes then.
    Unsure {
        again: Moment,
        waited: Duration,
    },
}
const FIRST: Duration = Duration::from_secs(15);
const LONGEST: Duration = Duration::from_secs(5 * 60);

/// What is known of a harness's program.
#[derive(Debug, PartialEq)]
pub struct Installed<'a> {
    /// `None`: it wasn't there.
    pub program: Option<&'a Program>,
    /// When that was seen. What was tried since, and came to nothing, changes neither.
    pub at: Wall,
}
/// `None`: nobody knows yet.
pub fn installed<'a>(model: &'a Model, harness: &HarnessId) -> Option<Installed<'a>> {
    let (program, at) = model[Harnesses].found.get(harness)?.last.as_ref()?;
    Some(Installed { program: program.as_ref(), at: *at })
}
pub(super) fn offer<'a>(model: &'a Model, harness: &HarnessId) -> Option<&'a install::Offer> {
    model[Harnesses].found.get(harness).filter(|known| known.now == Now::Certain)?.offer.as_ref()
}
/// What a start goes by. (Where nobody asks a shell, none can still answer.)
pub(super) fn said(model: &Model, harness: &HarnessId) -> Shell {
    model[Harnesses].found.get(harness).map_or(Shell::HasNone, |known| known.shell.clone())
}

/// **Everything is looked for once more,** and the login shell is asked again: there is another environment, or somebody has installed
/// something. Until it is found the last answer stays.
pub fn anew(cx: &mut Cx<'_>) {
    for adapter in adapter::all(cx.model) {
        let harness = id(*adapter);
        let old = cx.model[Harnesses].found.get(&harness);
        let known = Known {
            offer: None,
            last: old.and_then(|old| old.last.clone()),
            now: Now::AtIt,
            shell: if can_ask(cx.model) { Shell::Unclear } else { Shell::HasNone },
            round: old.map_or(0, |old| old.round) + 1,
        };
        let (round, asks) = (known.round, known.shell == Shell::Unclear);
        cx.model[Harnesses].found.insert(harness, known);
        looks(cx, *adapter, Sent { round, wait: FIRST, asks });
    }
}
/// **A start came to nothing.** Then what is known of its program may not be so any more. It is looked for on the disk, and if it isn't
/// there the login shell is asked, as if it never had been. Whoever is at it already goes on. (In a unit of its own, as in `given_up`: a
/// refusal undoes the one of the start.)
pub fn again(cx: &mut Cx<'_>, harness: &HarnessId) {
    let Ok(adapter) = adapter::of(cx.model, harness) else { return };
    let asks = can_ask(cx.model);
    let Some(known) = cx.model[Harnesses].found.change(harness).filter(|known| known.now == Now::Certain) else { return };
    (known.now, known.round) = (Now::AtIt, known.round + 1);
    if asks {
        known.shell = Shell::Unclear;
    }
    let round = known.round;
    looks(cx, adapter, Sent { round, wait: FIRST, asks });
}
/// (Another kind of shell can't read our question, and has said its `PATH`.)
fn can_ask(model: &Model) -> bool {
    login::shell(model).is_some_and(|shell| reads_sh(shell.name()))
}
/// Whether this shell takes what is written for `sh`: any that isn't known for a language of its own. (`fish-3.7` is `fish`.)
fn reads_sh(shell: &str) -> bool {
    const OTHERS: [&str; 15] = ["fish", "nu", "nushell", "xonsh", "elvish", "tcsh", "csh", "pwsh", "pwsh-preview", "powershell", "ysh", "ion", "murex", "rc", "es"];
    !OTHERS.contains(&shell.trim_end_matches(|it: char| it.is_ascii_digit() || it == '.' || it == '-'))
}

/// Somebody who looks, or asks the shell.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sent {
    round: u64,
    /// Before the next try, if this one comes to nothing.
    wait: Duration,
    /// Whether the shell is asked if it isn't on the disk.
    asks: bool,
}
fn looks(cx: &mut Cx<'_>, adapter: &'static dyn Harness, sent: Sent) {
    let shell = said(cx.model, &id(adapter));
    let begun = Places::of(cx.model, adapter.facts()).and_then(|places| cx.begin(on::work(OnDisk { adapter, places, shell }), Looked { adapter, sent }));
    if begun.is_err() {
        unsure(cx, adapter, sent.wait);
    }
}
#[derive(Debug, PartialEq)]
struct OnDisk {
    adapter: &'static dyn Harness,
    places: Places,
    shell: Shell,
}
impl Work for OnDisk {
    type Made = (Sought, Option<install::Plan>);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let facts = self.adapter.facts();
        let saw = on_disk(outside.files(), &self.places, facts, &self.shell);
        let plan = install::plan(outside.files(), &self.places, facts, &saw);
        Ok((saw, plan))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Looked {
    adapter: &'static dyn Harness,
    sent: Sent,
}
impl Step for Looked {
    type Came = (Sought, Option<install::Plan>);
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let Self { adapter, sent: sent @ Sent { round, wait, asks } } = self;
        if is_on(cx, adapter, round) {
            let came = came.map(|(saw, plan)| {
                change(cx, adapter).offer = plan.map(|plan| install::Offer::new(cx, plan));
                saw
            });
            match came {
                Ok(Sought::There(program)) => certain(cx, adapter, Some(program)),
                Ok(Sought::NotThere | Sought::Unsure(_)) if asks => {
                    change(cx, adapter).shell = Shell::Unclear;
                    let begun = asking(cx, adapter.facts()).and_then(|look| cx.begin(on::work(look), Asked { adapter, sent }));
                    if begun.is_err() {
                        unsure(cx, adapter, wait);
                    }
                }
                Ok(Sought::NotThere) => certain(cx, adapter, None),
                Ok(Sought::Unsure(_)) | Err(_) => unsure(cx, adapter, wait),
            }
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Looked {}
fn is_on(cx: &Cx<'_>, adapter: &dyn Harness, round: u64) -> bool {
    cx.model[Harnesses].found.get(&id(adapter)).is_some_and(|known| known.round == round)
}
fn change<'a>(cx: &'a mut Cx<'_>, adapter: &dyn Harness) -> &'a mut Known {
    cx.model[Harnesses].found.change(&id(adapter)).expect("it is looked for")
}
fn certain(cx: &mut Cx<'_>, adapter: &dyn Harness, program: Option<Program>) {
    let at = cx.now().wall;
    let known = change(cx, adapter);
    (known.last, known.now) = (Some((program, at)), Now::Certain);
}
fn unsure(cx: &mut Cx<'_>, adapter: &dyn Harness, wait: Duration) {
    let again = cx.now().mono.after(wait);
    change(cx, adapter).now = Now::Unsure { again, waited: wait };
}

/// Behind the mark one of these, and then what `command -v` has said, each with a zero at its end.
const ANSWERS: [&str; 2] = ["there", "none"];
/// As in a terminal that has just been opened. (Its name is a word of ours, and no other can be in it. The shell's files may have it end
/// at whatever fails: here nothing does.)
fn asking(cx: &Cx<'_>, facts: &Facts) -> Result<Look, Refusal> {
    let program = login::shell(cx.model).expect("it is unclear only if there is one");
    let ([there, none], name) = (ANSWERS, facts.program);
    let asks = format!(r#"if a=$(command -v {name}); then b={there}; else b={none}; fi; {SAYS_MARK}; printf '%s\000%s\000' $b "$a""#);
    let args = ["-l", "-c", &asks].map(String::from).into();
    let env = Env { is_for: For::User, sets: BTreeMap::new() };
    launch::look(cx, Spec { program, args, folder: cx.model.engine.setup().home.clone(), env })
}
#[derive(Debug, Clone, PartialEq)]
struct Asked {
    adapter: &'static dyn Harness,
    sent: Sent,
}
impl Step for Asked {
    type Came = Said;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Said, Refusal>) -> Outcome<Done> {
        let Self { adapter, sent } = self;
        if is_on(cx, adapter, sent.round) {
            match came.map_or(Shell::Unclear, |said| read(&said, adapter.facts().program)) {
                Shell::Unclear => unsure(cx, adapter, sent.wait),
                shell => {
                    change(cx, adapter).shell = shell;
                    // (once more from the beginning: what the shell says is a place like the others, and is looked at)
                    looks(cx, adapter, Sent { asks: false, ..sent });
                }
            }
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Asked {}
/// Only two answers are clear: the path of a program of this name, or `command -v`'s own no. The files of the shell can print whatever
/// they want before it and behind it, and end it as they want: without the mark nobody has answered.
fn read(said: &Said, name: &str) -> Shell {
    let Some((_, answer)) = login::at_mark(&said.out).filter(|_| !said.cut) else { return Shell::Unclear };
    let mut parts = answer.split_inclusive(|it| *it == 0).map_while(|part| str::from_utf8(part.strip_suffix(b"\0")?).ok());
    match (parts.next(), parts.next()) {
        (Some(it), Some(at)) if it == ANSWERS[0] => Place::new(at).ok().filter(|at| at.name() == name).map_or(Shell::Unclear, Shell::Has),
        (Some(it), Some("")) if it == ANSWERS[1] => Shell::HasNone,
        _ => Shell::Unclear,
    }
}

pub(super) fn next(model: &Model) -> Option<Moment> {
    model[Harnesses].found.iter().filter_map(|(_, known)| if let Now::Unsure { again, .. } = known.now { Some(again) } else { None }).min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    for adapter in adapter::all(cx.model) {
        let Some(known) = cx.model[Harnesses].found.change(&id(*adapter)) else { continue };
        if let Now::Unsure { again, waited } = known.now
            && again <= now
        {
            known.now = Now::AtIt;
            let sent = Sent { round: known.round, wait: (waited * 2).min(LONGEST), asks: known.shell == Shell::Unclear };
            looks(cx, *adapter, sent);
        }
    }
}
pub(super) fn check(model: &Model) {
    for (harness, known) in model[Harnesses].found.iter() {
        if known.now == Now::Certain {
            let (program, _) = known.last.as_ref().expect("a certain answer is there");
            assert!(program.is_some() || known.shell != Shell::Unclear, "{harness} is said not to be there, and the login shell hasn't said so");
        }
        if let Now::Unsure { waited, .. } = known.now {
            assert!((FIRST..=LONGEST).contains(&waited), "{harness} is tried again after {waited:?}");
        }
    }
}

/// How it stands with it, for whoever wants to start one.
pub(super) fn row(model: &Model, adapter: &dyn Harness) -> StartRow {
    let (harness, facts) = (id(adapter), adapter.facts());
    let mut needs = None;
    let state = match installed(model, &harness).map(|it| it.program) {
        None => StartState::Looking,
        Some(None) => StartState::Missing,
        Some(Some(program)) => {
            let mut oldest = facts.ways.iter().map(|way| way.from).min().expect("each can be run in some way");
            if let Some(floor) = super::rules::effective_min_version(model, &harness, harness.as_str()) {
                oldest = oldest.max(floor);
            }
            if program.version.is_some_and(|version| version < oldest) {
                needs = Some(Line::cleaned(&format!("{} {} or later", facts.name, written(oldest))));
                StartState::TooOld
            } else {
                StartState::Ready
            }
        }
    };
    StartRow { name: Line::cleaned(facts.name), harness, state, account: None, accounts: None, model: None, needs, skips_permissions: None, install: None }
}
