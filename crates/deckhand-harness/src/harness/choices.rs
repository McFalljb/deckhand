//! What the user chose for a harness, everywhere and in each project, and what a start makes of that.
//!
//! | Of a start | The user, by hand | Whoever else: an agent, a job, a script |
//! |---|---|---|
//! | the model, how much it thinks | said, else what it had, its profile's, the project's, everywhere's | the same, without everywhere's |
//! | flags | their own, and the project's or, without any there, everywhere's | their own (`own`), and the project's that are `Safe` |
//! | that it never asks | the project's, else everywhere's | never |
//! | the account | `accounts` | the same |
//!
//! **What was saved is read anew at each start.** It is written down nowhere as if somebody had said it: `Applied` has what came of it, and
//! from whom.
//!
//! **A choice that isn't there and one that can't be read are two things.** With the first a start goes on; with the second nobody knows
//! which account it would be, and it is refused before anything of it is made (`choices_unreadable`). Only whoever sits at this window can
//! start one all the same, for once, and only as long as it is so. One whose account is gone is a third: `project_choice_gone`.

use std::fmt;

use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        agents::{AgentConfigure, AgentConfigureReset, HarnessSetting},
        library::{ChangeReply, LedgerKind},
    },
    error::{ChoiceDetail, Detail, ErrorCode, Refusal},
    id::{ChangeId, ProjectId},
    policy::Reach,
    text::{AccountName, HarnessId, Line},
    view::{HarnessChoice, ProjectStart, SettingsView, StartRow, StartView},
    which::Place as At,
};
use serde::{Deserialize, Serialize};

use super::{
    Harness, Harnesses, Wish, accounts,
    accounts::{From, Picked},
    adapter::{self, Facts},
    find,
    flags::{self, Given},
    started::{Row, Started},
};
use crate::{
    activity::Account,
    engine::{Cx, Handle, Outcome, Warning},
    ledger,
    model::{Model, place::Place},
    views::See,
    workspace,
};

/// For one harness in one place. What isn't there nobody chose there.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    /// By its folder. The name is what it was called then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<Account>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thinking: Option<Line>,
    /// What it goes on with at a limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fallback: Option<Line>,
    /// Word by word. None at all is a choice, too: then those for everywhere don't count here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    flags: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    never_asks: Option<bool>,
    /// Whether the project uses it for new sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    used: Option<bool>,
}
/// (A flag can hold a secret, and this ends in logs.)
impl fmt::Debug for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Choice({} flags)", self.flags.as_ref().map_or(0, Vec::len))
    }
}
type Key = (Option<ProjectId>, HarnessId);
/// What a change took the place of, for as long as the ledger has that change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Replaced {
    rows: Vec<Was>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Was {
    at: Key,
    was: Choice,
    is: Choice,
}
impl Choice {
    /// Takes back what one change did, and nothing that others did since. `false`: one of them did the same.
    fn goes_back(&mut self, was: &Self, is: &Self) -> bool {
        fn one<T: Clone + PartialEq>(now: &mut T, was: &T, is: &T) -> bool {
            let fits = was == is || now == is;
            if was != is && fits {
                *now = was.clone();
            }
            fits
        }
        one(&mut self.account, &was.account, &is.account)
            & one(&mut self.model, &was.model, &is.model)
            & one(&mut self.thinking, &was.thinking, &is.thinking)
            & one(&mut self.fallback, &was.fallback, &is.fallback)
            & one(&mut self.flags, &was.flags, &is.flags)
            & one(&mut self.never_asks, &was.never_asks, &is.never_asks)
            & one(&mut self.used, &was.used, &is.used)
    }
}

// ---- what there is

/// Whether what holds in this place can be read. (A row whose key can't be read can be about any.)
fn is_readable(model: &Model, project: Option<ProjectId>, harness: &HarnessId) -> bool {
    let rows = &model[Harnesses].choices;
    !rows.has_unread_key() && [project, None].iter().all(|place| !matches!(rows.find(&(*place, harness.clone())), Some(Err(_))))
}
static NONE: Choice = Choice { account: None, model: None, thinking: None, fallback: None, flags: None, never_asks: None, used: None };
/// The project's, and those for everywhere. One that can't be read chose nothing, for whoever has asked `is_readable`. The other one counts
/// all the same.
fn both<'a>(model: &'a Model, project: Option<ProjectId>, harness: &HarnessId) -> [&'a Choice; 2] {
    let row = |place| model[Harnesses].choices.get(&(place, harness.clone())).unwrap_or(&NONE);
    [project.map_or(&NONE, |project| row(Some(project))), row(None)]
}
pub(super) fn default_account<'a>(model: &'a Model, harness: &HarnessId) -> Option<&'a Account> {
    both(model, None, harness)[1].account.as_ref()
}
/// Which harness a new session in this project starts with when none is named:
/// the last one used there (unless turned off for it), else one chosen for it, else the last used anywhere, else the first installed.
pub fn default_harness(model: &Model, project: Option<ProjectId>) -> Option<HarnessId> {
    let it = &model[Harnesses];
    let known = |id: &HarnessId| adapter::of(model, id).is_ok();
    let allowed = |id: &HarnessId| known(id) && project.is_none_or(|p| it.choices.get(&(Some(p), id.clone())).and_then(|c| c.used) != Some(false));
    let last_for = |place: Option<ProjectId>| it.last.iter().filter(|((p, id), _)| *p == place && allowed(id)).max_by_key(|(_, row)| row.at).map(|((_, id), _)| id.clone());
    if let Some(id) = project.and_then(|p| last_for(Some(p))) {
        return Some(id);
    }
    if let Some(p) = project
        && let Some(id) = it.choices.iter().find_map(|((place, id), row)| (*place == Some(p) && row.used == Some(true) && known(id)).then(|| id.clone()))
    {
        return Some(id);
    }
    if let Some(id) = last_for(None) {
        return Some(id);
    }
    let all = adapter::all(model);
    all.iter().map(|h| adapter::id(*h)).find(|id| allowed(id) && find::installed(model, id).is_some()).or_else(|| all.iter().map(|h| adapter::id(*h)).find(|id| allowed(id)))
}
fn never_asks([project, everywhere]: [&Choice; 2]) -> bool {
    project.never_asks.or(everywhere.never_asks) == Some(true)
}

// ---- what a start makes of it

/// What an agent was started with beside what was said, and who had chosen that.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Applied {
    /// As the program started, including the user's settings of that moment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<(Line, From)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<(Line, From)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<From>,
}
pub(super) struct Settled {
    pub own: flags::Said,
    /// If neither it nor its profile says one.
    pub model: Option<(Line, From)>,
    pub thinking: Option<(Line, From)>,
    /// All of them, the saved ones first.
    pub flags: Vec<Given>,
    /// It goes on without its own, as the user isn't there to give those again that weaken it.
    pub is_bare: bool,
    /// The user gave each that weakens.
    pub by_user: bool,
    pub account: Option<Picked>,
    pub warnings: Vec<Line>,
}
/// **Refuses flags that whoever starts it may not give, or that its harness doesn't take:** those that were just said, for what was saved
/// falls away.
pub(super) fn settles(see: &See<'_>, wish: &Wish, harness: &'static dyn Harness) -> Result<Settled, Refusal> {
    let (model, facts) = (see.model, harness.facts());
    let mut warnings = vec![];
    let last = model[Harnesses].started.get(&wish.agent).and_then(Row::last);
    let own = own(facts, wish, last, &mut warnings)?;
    let by_user = may_weaken(facts, wish, last, &own)?;
    is_known(see, wish)?;
    let places @ [project, everywhere] = both(model, wish.project, &wish.harness);
    // (what its profile gave it, that says anew)
    let had = |of: fn(&Applied) -> &Option<(Line, From)>| last.filter(|_| !wish.anew).and_then(|its| of(&its.applied).as_ref()).filter(|(_, from)| *from != From::Profile);
    let by_hand = wish.by_hand;
    let choose = |before: Option<&(Line, From)>, of: fn(&Choice) -> &Option<Line>| {
        // Atlas explicitly omits the model to let the session remember the user's last pick.
        if wish.atlas.is_some() {
            return None;
        }
        let saved = [(project, From::Project, true), (everywhere, From::Everywhere, by_hand)];
        let saved = saved.into_iter().filter(|(.., counts)| *counts).find_map(|(it, from, _)| Some((of(it).clone()?, from)));
        before.map(|(it, _)| (it.clone(), From::Before)).or(saved)
    };
    let its_model = choose(had(|its| &its.model), |it| &it.model);
    let thinking = choose(had(|its| &its.thinking), |it| &it.thinking);

    let (saved, whose) = match (&project.flags, &everywhere.flags) {
        (Some(flags), _) => (flags.clone(), "this project"),
        (None, Some(flags)) if by_hand => (flags.clone(), "all projects"),
        _ => (vec![], ""),
    };
    // With a fresh-permission harness only the user may reuse a previous launch's custom flags.
    let is_bare = wish.unwatched && !own.others.is_empty() && (harness.fresh_permissions() || own.others.iter().any(Given::weakens));
    // Keep the original choices, but never grant permission from history or from a script.
    let fresh = harness.fresh_permissions() && !(by_hand && wish.gives_flags);
    let theirs: Vec<_> = own.others.iter().filter(|flag| !is_bare && (!fresh || !flag.weakens())).cloned().collect();
    let mut falls = |why: Refusal| {
        warnings.push(Line::cleaned(&format!("The flags that are saved for {} in {whose} were left out. {}", facts.name, why.message())));
        theirs.to_vec()
    };
    let saved = flags::to_save(facts, &saved).map(|all| all.into_iter().filter(|it| by_hand || it.is_safe()).collect::<Vec<_>>());
    let mut flags = saved.and_then(|saved| flags::merged(facts, &saved, &theirs)).unwrap_or_else(&mut falls);
    if by_hand && never_asks(places) {
        flags::never_asks(facts, &mut flags);
    }

    let account = account(model, wish, harness)?;
    warnings.extend(account.as_ref().and_then(|it| it.warns.clone()));
    Ok(Settled { own, model: its_model, thinking, flags, is_bare, by_user, account, warnings })
}
/// The account that a start gets: see `accounts`.
pub(super) fn account(model: &Model, wish: &Wish, harness: &'static dyn Harness) -> Result<Option<Picked>, Refusal> {
    let last = model[Harnesses].started.get(&wish.agent).and_then(Row::last);
    let [project, everywhere] = both(model, wish.project, &wish.harness);
    let asks = accounts::Asks {
        // (what was said once is a folder since)
        said: wish.chosen.account.as_ref().filter(|name| last.is_none_or(|its| its.chosen.account.as_ref() != Some(name) || its.account.is_none())),
        before: last.and_then(|its| its.account.as_ref()),
        project: wish.project.zip(project.account.as_ref()),
        everywhere: everywhere.account.as_ref(),
        place: wish.project,
    };
    accounts::pick(model, harness, &asks)
}
/// What is said for this start. What an agent had before and nobody said now is a saved one, too: its harness can take less since.
fn own(facts: &Facts, wish: &Wish, last: Option<&Started>, warnings: &mut Vec<Line>) -> Result<flags::Said, Refusal> {
    // (another model can say how much it thinks, and then that counts and not what was said with the last one)
    let has_another = last.is_some_and(|its| its.chosen.model != wish.chosen.model && its.chosen.thinking == wish.chosen.thinking);
    let thinking = wish.chosen.thinking.as_ref().filter(|_| !(has_another && wish.chosen.model.as_ref().is_some_and(|it| flags::with_thinking(facts, it.as_str()).is_some())));
    let said = |flags: &[String]| flags::said(facts, wish.chosen.model.as_ref(), thinking, flags);
    let is_saved = !wish.chosen.flags.is_empty() && last.is_some_and(|its| its.chosen.flags == wish.chosen.flags);
    said(&wish.chosen.flags).or_else(|why| {
        if !is_saved {
            return Err(why);
        }
        warnings.push(Line::cleaned(&format!("The flags that it had were left out. {}", why.message())));
        said(&[])
    })
}
/// **A flag that weakens is the user's to give:** now, by hand or in their script, or before, to this very agent. Whether they gave all of
/// those that are there.
fn may_weaken(facts: &Facts, wish: &Wish, last: Option<&Started>, own: &flags::Said) -> Result<bool, Refusal> {
    if wish.by_hand || wish.gives_flags {
        return Ok(true);
    }
    let had = last.filter(|its| its.chosen.by_user).and_then(|its| flags::said(facts, None, None, &its.chosen.flags).ok());
    let new: Vec<_> = own.others.iter().filter(|it| !had.as_ref().is_some_and(|had| had.others.contains(it))).cloned().collect();
    flags::only_harmless(facts, &new).map(|()| had.is_some())
}
/// Whether what was chosen there can be read, or the user at this window goes on without it, just this once.
fn is_known(see: &See<'_>, wish: &Wish) -> Result<(), Refusal> {
    let is_here = *see.who == Caller::UserHere {};
    let is_readable = is_readable(see.model, wish.project, &wish.harness);
    if wish.use_default_for_now {
        return match (is_here, is_readable) {
            (false, _) => Err(Refusal::new(ErrorCode::UserOnly, "Only the user at this window can start one with the defaults.")),
            (true, true) => Err(Refusal::new(ErrorCode::BadArguments, "What the project chose can be read again. Start it as always.")),
            (true, false) => Ok(()),
        };
    }
    if is_readable {
        return Ok(());
    }
    // (nobody else is told that there is a way around it)
    let way = if is_here { " Start it once with the defaults, or choose anew in Settings." } else { "" };
    Err(nobody_can_read(wish.project, &wish.harness, way))
}
fn nobody_can_read(project: Option<ProjectId>, harness: &HarnessId, way: &str) -> Refusal {
    let why = Refusal::new(ErrorCode::ChoicesUnreadable, format!("Deckhand can't read what was chosen for {harness} here.{way}"));
    let detail = |project| Detail::Choice(ChoiceDetail { project, harness: harness.clone(), account: None });
    if let Some(project) = project { why.with(detail(project)) } else { why }
}
pub(super) fn account_gone(project: ProjectId, harness: &HarnessId, name: &Line) -> Refusal {
    let why = Refusal::new(ErrorCode::ProjectChoiceGone, format!("The account {name}, which this project chose, isn't there any more. Choose another one, or the default."));
    why.with(Detail::Choice(ChoiceDetail { project, harness: harness.clone(), account: Some(name.clone()) }))
}
/// The account that a new agent would get there now. `said`: the one that whoever starts it names. `None`: its harness has no others.
/// (Where nobody can read what was chosen, nobody says that it would be the default.)
fn of_a_new_one(model: &Model, harness: &HarnessId, project: Option<ProjectId>, said: Option<&AccountName>) -> Result<Option<Account>, Refusal> {
    if !is_readable(model, project, harness) {
        return Err(nobody_can_read(project, harness, ""));
    }
    let [own, everywhere] = both(model, project, harness);
    let asks = accounts::Asks { said, before: None, project: project.zip(own.account.as_ref()), everywhere: everywhere.account.as_ref(), place: project };
    Ok(accounts::pick(model, adapter::of(model, harness)?, &asks)?.map(|it| it.account))
}
/// **What a new agent would be, for a question to the user.** The account's folder is in it: a name that another one has by then is another
/// question. `None`: it can't be started like this, and whoever starts it says why.
pub fn asks_for(model: &Model, harness: &HarnessId, project: Option<ProjectId>, said: Option<&AccountName>) -> Option<String> {
    let name = adapter::of(model, harness).ok()?.facts().name;
    let account = of_a_new_one(model, harness, project, said).ok()?;
    Some(account.map_or_else(|| name.into(), |it| format!("{name} as {} ({})", it.name, String::from(it.folder))))
}
/// The folder of the account that a new agent would have there now, for whoever starts it only later. `None`: as in `asks_for`.
pub fn account_for(model: &Model, harness: &HarnessId, project: Option<ProjectId>, said: Option<&AccountName>) -> Option<Place> {
    of_a_new_one(model, harness, project, said).ok().flatten().map(|it| it.folder)
}
/// Whether a new agent would be on another account of the caller's own harness. (One that can't be started is refused as such.) An error:
/// nobody can read what was chosen there, so nobody but the user can start one, and the user isn't asked about it either.
pub fn is_another_account(cx: &Cx<'_>, harness: &HarnessId, project: Option<ProjectId>, said: Option<&AccountName>) -> Result<bool, Refusal> {
    if cx.caller.is_user() {
        return Ok(false);
    }
    let would = match of_a_new_one(cx.model, harness, project, said) {
        Err(why) if why.code() == ErrorCode::ChoicesUnreadable => return Err(why),
        would => would.ok().flatten(),
    };
    let (Caller::Agent { agent, .. }, Some(would)) = (cx.caller, would) else { return Ok(false) };
    Ok(match cx.model[Harnesses].started.get(agent).and_then(Row::last) {
        Some(its) if its.harness != *harness => false,
        // (nobody knows which one it has)
        its => its.and_then(|its| its.account.as_ref()).is_none_or(|its| its.folder != would.folder),
    })
}

// ---- who still needs an account

pub(super) fn is_the_default(name: &AccountName) -> Refusal {
    Refusal::new(ErrorCode::NotNow, format!("{name} is the default. Choose another default first."))
}
/// Refused as long as somebody has chosen it: else their next start would be another account's.
pub(super) fn nobody_chose(see: &See<'_>, harness: &HarnessId, folder: &Place) -> Result<(), Refusal> {
    let rows = &see.model[Harnesses].choices;
    if rows.has_unread() {
        return Err(Refusal::new(ErrorCode::ChoicesUnreadable, "Deckhand can't read all that was chosen, so nobody knows which projects use this account."));
    }
    let theirs = rows.iter().filter(|((_, its), row)| its == harness && row.account.as_ref().is_some_and(|it| it.folder == *folder));
    let mut projects = vec![];
    for ((project, _), row) in theirs {
        let Some(project) = project else { return Err(is_the_default(&AccountName::new(row.account.as_ref().expect("just seen").name.as_str()).expect("it was one"))) };
        projects.push(workspace::folder_of(see.model, *project).map_or_else(|_| project.to_string(), |at| at.name().into()));
    }
    if projects.is_empty() {
        return Ok(());
    }
    Err(Refusal::new(ErrorCode::NotNow, format!("This account is chosen in {}. Choose another one there first.", projects.join(", "))))
}

// ---- the commands

fn key(it: &AgentConfigure) -> Key {
    (if let At::Project(project) = it.place { Some(project) } else { None }, it.harness.clone())
}
fn unreadable() -> Refusal {
    Refusal::new(ErrorCode::ChoicesUnreadable, "A newer Deckhand wrote what was chosen here, and this one can't read it. Have all choices start over first.")
}
fn unknown_flag(facts: &Facts) -> Refusal {
    Refusal::new(ErrorCode::Unsupported, format!("Deckhand knows no flag with which {} never asks.", facts.name))
}
/// The row as it would be. It says why it can't, and changes nothing.
fn with(model: &Model, it: &AgentConfigure) -> Result<(Choice, Choice), Refusal> {
    let harness = adapter::of(model, &it.harness)?;
    let (facts, key) = (harness.facts(), key(it));
    if let Some(project) = key.0 {
        workspace::is_listed(model, project)?;
    }
    let was = match model[Harnesses].choices.find(&key) {
        Some(Err(_)) => return Err(unreadable()),
        found => found.and_then(Result::ok).cloned().unwrap_or_default(),
    };
    let mut is = was.clone();
    match &it.set {
        HarnessSetting::Model(it) => {
            let said = flags::said(facts, it.model.as_ref(), it.thinking.as_ref(), &[])?;
            (is.model, is.thinking) = (said.model, said.thinking);
        }
        HarnessSetting::Flags(it) => {
            let words = it.flags.as_ref().map(|line| flags::split(line.as_str())).transpose()?;
            words.iter().try_for_each(|words| flags::to_save(facts, words).and_then(|_| flags::in_a_line(words)).map(drop))?;
            is.flags = words;
        }
        HarnessSetting::Account(it) => {
            let one = it.account.as_ref().map(|name| accounts::find(model, harness, name)).transpose()?;
            if let Some(gone) = one.as_ref().filter(|one| one.is_gone) {
                return Err(Refusal::new(ErrorCode::NotFound, format!("The folder of {} isn't there.", gone.name)));
            }
            if key.0.is_none() && facts.accounts.is_some_and(|it| it.shared.is_some()) {
                return Err(Refusal::new(ErrorCode::Unsupported, format!("The accounts of {} have their default in a list that Pi has, too. Choose it with `agent.account.set_default`.", facts.name)));
            }
            if let Some(one) = &one {
                accounts::available(model, &key.1, &one.folder)?;
            }
            is.account = one.map(|one| Account { name: Line::cleaned(one.name.as_str()), folder: one.folder });
        }
        HarnessSetting::Fallback(it) => is.fallback = flags::said(facts, it.model.as_ref(), None, &[])?.model,
        HarnessSetting::SkipPermissions(it) => {
            if it.on == Some(true) && facts.flags.never_asks.is_none() {
                return Err(unknown_flag(facts));
            }
            is.never_asks = it.on;
        }
        HarnessSetting::Use(it) => is.used = it.on,
    }
    Ok((was, is))
}
/// Whether an agent that the user starts there asks less from then on, or may more. **When in doubt, it does:** in another account's folder
/// are settings that nobody here has read.
fn weakens(model: &Model, key: &Key, was: &Choice, is: &Choice) -> bool {
    let Ok(facts) = adapter::of(model, &key.1).map(Harness::facts) else { return true };
    if !is_readable(model, key.0, &key.1) {
        return true;
    }
    let everywhere = both(model, None, &key.1)[1];
    let all = |row: &Choice| {
        let [project, everywhere] = if key.0.is_some() { [row, everywhere] } else { [&NONE, row] };
        let saved = project.flags.as_ref().or(everywhere.flags.as_ref()).cloned().unwrap_or_default();
        flags::to_save(facts, &saved).map(|mut all| {
            if never_asks([project, everywhere]) {
                flags::never_asks(facts, &mut all);
            }
            all
        })
    };
    let flags = (was.flags.as_ref(), was.never_asks) != (is.flags.as_ref(), is.never_asks) && all(was).and_then(|was| Ok(flags::weakens(&all(is)?, &was))).unwrap_or(true);
    flags || was.account.as_ref().map(|it| &it.folder) != is.account.as_ref().map(|it| &it.folder)
}
/// All of them in one change. `undoes`: the one that this takes back.
fn puts(cx: &mut Cx<'_>, action: &str, what: &str, rows: Vec<Was>, undoes: Option<ChangeId>) -> ChangeId {
    let change = ledger::chosen(cx, LedgerKind::Settings, Line::cleaned(action), Line::cleaned(what), undoes, |change| AgentConfigureReset { change: Some(change) }.into());
    let mine = &mut cx.model[Harnesses];
    for Was { at, is, .. } in &rows {
        if *is == Choice::default() { drop(mine.choices.remove(at)) } else { drop(mine.choices.insert(at.clone(), is.clone())) }
    }
    mine.replaced.insert(change, Replaced { rows });
    // (whoever is told that their agents ask again can rely on it)
    cx.lasts();
    change
}
fn what_of(it: &HarnessSetting) -> &'static str {
    match it {
        HarnessSetting::Model(_) => "model",
        HarnessSetting::Flags(_) => "flags",
        HarnessSetting::Account(_) => "account",
        HarnessSetting::Fallback(_) => "fallback",
        HarnessSetting::SkipPermissions(_) => "skip_permissions",
        HarnessSetting::Use(_) => "use",
    }
}
fn names((project, harness): &Key, what: &str) -> String {
    project.map_or_else(|| format!("{harness} {what}, everywhere"), |project| format!("{harness} {what}, {project}"))
}
impl Handle<Harnesses> for AgentConfigure {
    /// (In Settings the user sees what holds everywhere. What only one project has is easily forgotten)
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let is_asked = matches!(self.set, HarnessSetting::Flags(_) | HarnessSetting::SkipPermissions(_)) && matches!(self.place, At::Project(_));
        let (was, is) = is_asked.then(|| with(cx.model, self).ok())??;
        let key = key(self);
        weakens(cx.model, &key, &was, &is).then(|| Warning::new(&names(&key, what_of(&self.set)), "Whoever is started there by hand can ask less from then on, or do more."))
    }
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        // (whoever may choose nothing here isn't told why this can't be: `run` says it to those who may)
        let weakens = with(cx.model, self).map_or(true, |(was, is)| weakens(cx.model, &key(self), &was, &is));
        Ok(Target::new(Reach::AllLocal, Is::harness_setting(self, weakens)))
    }
    /// (Their yes is to this account and to these flags. What stands behind a flag isn't said. Nor is which model a project is to have:
    /// whoever sees the question elsewhere isn't told that in Settings either.)
    fn asks(&self, cx: &Cx<'_>) -> String {
        let what = names(&key(self), what_of(&self.set));
        let named = |all: [Option<Line>; 2], none: &str| match all.into_iter().flatten().map(|it| it.as_str().to_owned()).reduce(|all, it| format!("{all}, {it}")) {
            Some(_) if matches!(self.place, At::Project(_)) => "another one, which isn't named here".into(),
            all => all.unwrap_or(none.into()),
        };
        let to = match (&self.set, with(cx.model, self)) {
            (_, Err(_)) => "something that can't be".into(),
            (HarnessSetting::Account(_), Ok((_, is))) => is.account.map_or("the default".into(), |it| format!("{} ({})", it.name, String::from(it.folder))),
            (HarnessSetting::Model(_), Ok((_, is))) => named([is.model, is.thinking], "the default"),
            (HarnessSetting::Flags(_), Ok((_, is))) => {
                let facts = adapter::of(cx.model, &self.harness).map(Harness::facts);
                let all = facts.and_then(|facts| flags::to_save(facts, is.flags.as_deref().unwrap_or_default())).unwrap_or_default();
                let less = if all.iter().any(Given::weakens) { ", with which it can ask less, or do more" } else { "" };
                if all.is_empty() { "none".into() } else { all.iter().map(Given::name).collect::<Vec<_>>().join(", ") + less }
            }
            (HarnessSetting::Fallback(_), Ok((_, is))) => named([is.fallback, None], "none"),
            (HarnessSetting::SkipPermissions(_), Ok((_, is))) => format!("{:?}", is.never_asks),
            (HarnessSetting::Use(_), Ok((_, is))) => format!("{:?}", is.used),
        };
        format!("Set {what} to {to}.")
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ChangeReply> {
        let (at, (was, is)) = (key(&self), with(cx.model, &self)?);
        let what = names(&at, what_of(&self.set));
        Ok(ChangeReply { change: Some(puts(cx, "chosen", &what, vec![Was { at, was, is }], None)), proposal: None }.into())
    }
}
/// (For whoever names only an account.)
pub(super) fn set_default_account(cx: &mut Cx<'_>, harness: &HarnessId, account: Option<Account>) -> Result<ChangeId, Refusal> {
    let at = (None, harness.clone());
    let was = match cx.model[Harnesses].choices.find(&at) {
        Some(Err(_)) => return Err(unreadable()),
        found => found.and_then(Result::ok).cloned().unwrap_or_default(),
    };
    let is = Choice { account, ..was.clone() };
    let what = names(&at, "account");
    Ok(puts(cx, "chosen", &what, vec![Was { at, was, is }], None))
}
impl Handle<Harnesses> for AgentConfigureReset {
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let is_unread = self.change.is_none() && cx.model[Harnesses].choices.has_unread();
        is_unread.then(|| Warning::new(&"unread", "What this Deckhand can't read of them is gone for good then, and an undo doesn't bring it back."))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ChangeReply> {
        let Some(change) = self.change else {
            let rows = cx.model[Harnesses].choices.iter().filter(|((project, _), _)| project.is_some());
            let rows = rows.map(|(at, was)| Was { at: at.clone(), was: was.clone(), is: Choice::default() }).collect();
            // (one for everywhere, too: nobody could choose anew there)
            cx.model[Harnesses].choices.let_go_of(|_| true);
            return Ok(ChangeReply { change: Some(puts(cx, "started over", "the choices of all projects", rows, None)), proposal: None }.into());
        };
        ledger::can_go_back(cx.model, cx.caller, change)?;
        let Some(Replaced { rows }) = cx.model[Harnesses].replaced.get(&change).cloned() else { return Err(ledger::unknown(change)) };
        let mut back = vec![];
        for Was { at, was, is } in rows {
            // (a project that is gone has no choices)
            if at.0.is_some_and(|project| workspace::is_listed(cx.model, project).is_err()) {
                continue;
            }
            let now = match cx.model[Harnesses].choices.find(&at) {
                Some(Err(_)) => return Err(unreadable()),
                found => found.and_then(Result::ok).cloned().unwrap_or_default(),
            };
            let mut to = now.clone();
            if !to.goes_back(&was, &is) {
                return Err(Refusal::new(ErrorCode::Stale, "Something else was chosen there since."));
            }
            if let Some(account) = to.account.as_ref().filter(|it| now.account.as_ref() != Some(it)) {
                accounts::available(cx.model, &at.1, &account.folder)?;
                let all = accounts::all(cx.model, adapter::of(cx.model, &at.1)?)?;
                if !all.iter().any(|it| it.folder == account.folder && !it.is_gone) {
                    return Err(Refusal::new(ErrorCode::Gone, format!("The account {} isn't there any more. Add it again first.", account.name)));
                }
            }
            back.push(Was { at, was: now, is: to });
        }
        // (the ledger tells an undo by what it is about)
        let what = if let [Was { at, was, is }] = &back[..] { names(at, one_of(was, is)) } else { "the choices of all projects".into() };
        Ok(ChangeReply { change: Some(puts(cx, "undone", &what, back, Some(change))), proposal: None }.into())
    }
}
fn one_of(was: &Choice, is: &Choice) -> &'static str {
    match () {
        () if was.account != is.account => "account",
        () if was.flags != is.flags => "flags",
        () if was.fallback != is.fallback => "fallback",
        () if was.never_asks != is.never_asks => "skip_permissions",
        () if was.used != is.used => "use",
        () => "model",
    }
}

// ---- what becomes of them

/// A project was let go of, and its choices with it. (One that can't be read stays, until the user has all start over.)
pub(super) fn forgets(cx: &mut Cx<'_>, project: ProjectId) {
    let mine = &mut cx.model[Harnesses];
    mine.choices.remove_each(|(its, _), _| *its == Some(project));
    mine.last.remove_each(|(its, _), _| *its == Some(project));
}
/// What a change replaced stays as long as that can be undone.
pub(super) fn sweeps(cx: &mut Cx<'_>) {
    let over: Vec<_> = cx.model[Harnesses].replaced.iter().map(|(id, _)| *id).filter(|id| !ledger::is_there(cx.model, *id)).collect();
    over.iter().for_each(|id| drop(cx.model[Harnesses].replaced.remove(id)));
}
pub(super) fn check(model: &Model) {
    for ((project, harness), row) in model[Harnesses].choices.iter() {
        assert!(*row != Choice::default(), "nothing is chosen for {harness} in {project:?}, and there is a row");
    }
}

// ---- who sees them

/// (Which model a project has is a name that somebody gave it, and can name their provider: for whoever is at this machine.)
pub(super) fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    let model = see.model;
    let last = |at: &Key| model[Harnesses].last.get(at)?.account.clone();
    let keys = model[Harnesses].choices.iter().map(|(at, _)| at).chain(model[Harnesses].last.iter().map(|(at, _)| at));
    let is_shown = |project: &Option<ProjectId>| project.is_none_or(|project| workspace::is_listed(model, project).is_ok());
    let keys: std::collections::BTreeSet<_> = keys.filter(|(project, _)| is_shown(project)).cloned().collect();
    let choices = keys.into_iter().filter_map(|at| {
        let harness = adapter::of(model, &at.1).ok()?;
        let row = model[Harnesses].choices.get(&at).cloned().unwrap_or_default();
        let name = |folder: &Place| accounts::name_of(model, harness, folder);
        let shown = |it: Option<Line>| it.filter(|_| at.0.is_none() || !see.is_elsewhere());
        Some(HarnessChoice {
            harness: at.1.clone(),
            project: at.0,
            account: row.account.as_ref().map(|it| name(&it.folder).or_else(|| AccountName::new(it.name.as_str()).ok())).unwrap_or_default(),
            last_account: last(&at).and_then(|folder| name(&folder)),
            model: shown(row.model),
            thinking: shown(row.thinking),
            fallback: shown(row.fallback),
            skips_permissions: row.never_asks,
            used_here: row.used,
            flag_count: row.flags.as_ref().map(|it| flags::read(harness.facts(), it).map_or(it.len(), |all| all.len()) as u32),
            flags: row.flags.as_ref().and_then(|it| see.only_here(flags::in_a_line(it).ok()?)),
        })
    });
    view.choices = choices.collect();
    view.choices_problem = model[Harnesses].choices.has_unread().then(|| Line::cleaned("A newer Deckhand wrote some of them, and this one can't read those."));
    view.accounts = accounts::rows(see);
    view.extensions = adapter::all(model).iter().flat_map(|it| it.extensions(model)).collect();
}
pub(super) fn in_start(see: &See<'_>) -> Option<StartView> {
    let model = see.model;
    let row = |harness: &'static dyn Harness, project: Option<ProjectId>| {
        let id = adapter::id(harness);
        let [own, everywhere] = both(model, project, &id);
        let asks = accounts::Asks { said: None, before: None, project: project.zip(own.account.as_ref()), everywhere: everywhere.account.as_ref(), place: project };
        let account = accounts::pick(model, harness, &asks);
        let row = find::row(model, harness);
        let shown = own.model.clone().filter(|_| !see.is_elsewhere());
        let is_readable = is_readable(model, project, &id);
        let needs = match &account {
            _ if !is_readable => Some(Line::cleaned("What was chosen here can't be read.")),
            Err(why) if why.code() != ErrorCode::Busy => Some(Line::cleaned(why.message())),
            _ => None,
        };
        let names = accounts::names(model, harness);
        StartRow {
            account: account.ok().flatten().filter(|_| names.is_some() && is_readable).and_then(|it| accounts::name_of(model, harness, &it.account.folder)),
            accounts: names,
            model: if own.model.is_some() { shown } else { everywhere.model.clone() },
            needs: row.needs.clone().or(needs),
            skips_permissions: never_asks([own, everywhere]).then_some(true),
            ..row
        }
    };
    let all = adapter::all(model);
    let mut everywhere: Vec<_> = all.iter().map(|it| row(*it, None)).collect();
    let rows = &model[Harnesses].choices;
    let chosen = rows.iter().map(|(at, _)| at.clone()).chain(rows.unread()).filter_map(|(project, _)| project).chain(model[Harnesses].last.iter().filter_map(|((project, _), _)| *project));
    let projects = chosen.collect::<std::collections::BTreeSet<_>>().into_iter().filter(|project| workspace::is_listed(model, *project).is_ok());
    let projects: Vec<_> = projects.map(|project| ProjectStart { project, rows: all.iter().map(|it| row(*it, Some(project))).filter(|row| !everywhere.contains(row)).collect() }).collect();
    if see.only_here(()).is_some() {
        for row in &mut everywhere {
            row.install = find::offer(model, &row.harness).map(|offer| offer.shown(see, &row.harness)).or_else(|| super::install::rule_offer(model, &row.harness, row.state));
        }
    }
    let last = model[Harnesses].last.iter().filter(|((project, _), _)| project.is_none()).max_by_key(|(_, row)| row.at).map(|((_, harness), _)| harness.clone());
    (!everywhere.is_empty()).then_some(StartView {
        everywhere,
        projects: projects.into_iter().filter(|it| !it.rows.is_empty()).collect(),
        machines: None,
        last,
        installer: super::installer(model).and_then(|it| see.only_here(it)),
    })
}

/// A checked offline choice has no authority to skip permissions or select another account.
pub fn brings_choice(cx: &mut Cx<'_>, project: ProjectId, harness: HarnessId, account: Option<Account>, model: Option<Line>, thinking: Option<Line>, saved_flags: &str) -> Result<(), Refusal> {
    workspace::is_listed(cx.model, project)?;
    let facts = adapter::of(cx.model, &harness)?.facts();
    if account.as_ref().is_some_and(|a| facts.accounts.is_none() || !workspace::account_roots(cx.model).any(|p| p == &a.folder)) {
        return Err(Refusal::new(ErrorCode::NoAccess, "Unknown account folder."));
    }
    let said = flags::said(facts, model.as_ref(), thinking.as_ref(), &[])?;
    let flags = flags::split(saved_flags)?;
    flags::to_save(facts, &flags)?;
    flags::in_a_line(&flags)?;
    let key = (Some(project), harness);
    let rows = &mut cx.model[Harnesses].choices;
    if rows.find(&key).is_some() {
        return Err(Refusal::new(ErrorCode::AlreadyExists, "A project choice is already stored."));
    }
    rows.insert(key, Choice { account, model: said.model, thinking: said.thinking, flags: Some(flags), ..Choice::default() });
    Ok(())
}
pub fn stored_choices(model: &Model) -> std::collections::BTreeMap<(Option<ProjectId>, HarnessId), Choice> {
    model[Harnesses].choices.iter().map(|(key, value)| (key.clone(), value.clone())).collect()
}
