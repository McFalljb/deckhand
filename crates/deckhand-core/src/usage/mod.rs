//! How much is used of what the user pays for: the limits of each account, and what Pi's chats came to.
//!
//! **One record for each account is the only home of what is known of it** ([`limits::Known`]): the page, the settings, `usage.refresh` and
//! the check before a start all go by that, and nobody else asks a harness for the same.
//!
//! Deckhand reads no sign-in and asks no provider. A harness is asked, by its own program and with its own sign-in ([`Reads`]), or says it
//! by itself in a tab's status line. What Pi used stands in its chats.
//!
//! | Who | Says or asks | |
//! |---|---|---|
//! | whoever knows the accounts | which there are, each time that they change | [`accounts_are`] |
//! | an adapter | how its harness is asked. When, is decided here | [`Reads`], in [`AllAbove`] |
//! | whoever starts an agent | whether its account can be used now | [`is_limit_reached`] |
//! | the adapter of Claude Code | the status line of a new tab, and the user's own | [`has_status_line`], [`footer_at_start`], [`users_footer`] |

mod claude;
mod codex;
mod footer;
mod limits;
mod pi;
#[cfg(test)]
mod proofs;
mod sums;
#[cfg(test)]
pub(crate) mod testing;
mod when;

use std::{sync::Arc, time::Duration};

use deckhand_files::transcript::Harness;
use deckhand_protocol::{
    activity::ActivityState,
    agent::{Fact, UsageFact},
    command::desk::{Done, UsageRefresh, UsageReply, UsageSetSources},
    error::{ErrorCode, Refusal},
    id::AgentId,
    text::{AccountName, HarnessId, Line, Sha256, Wall},
    view::{NothingMore, RoleUsage, SettingsView, UsageRow, UsageSourceRow, UsageState, UsageView},
};
use hkdf::hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};

pub use claude::{Claude, ENVIRONMENT as CLAUDE_ENVIRONMENT, FLAGS as CLAUDE_FLAGS, SERVERS as CLAUDE_SERVERS};
pub use codex::Codex;
pub use footer::{ClaudeTab, StatusLine, USERS_FOOTER, WhyTheirs, footer_at_start, users_footer};
pub use limits::{Answer, Limit, Next, Talk};
use limits::{Known, Live as Said};
use when::{Local, Reading, Tries};

use crate::{
    activity,
    engine::{Cx, Handle, LinkId, Now, On, Outcome, Step, links, on},
    model::{
        self, Domain, Model,
        place::{Place, Words},
        rows::state,
    },
    settings,
    views::See,
};
use deckhand_holder_wire::Moment;

/// How long a harness's program may take to answer, and how much it may print until then, in bytes.
pub const ANSWER_WAIT: Duration = Duration::from_secs(30);
pub const OUTPUT_MAX: usize = 256 << 10;
/// Somebody asked by hand, and wants to hear what came of it.
const REFRESH_WAIT: Duration = Duration::from_secs(120);
const ACCOUNTS_MAX: usize = 64;
/// Of what a program says went wrong, in bytes.
const PROBLEM_MAX: usize = 160;

/// Whose account: by the folder of its sign-in, and never by its name. `None`: the harness's own.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SignIn {
    pub harness: HarnessId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<Place>,
}
/// An account that there is.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub of: SignIn,
    pub name: Option<AccountName>,
    /// The folder with its sign-in, also of the harness's own.
    pub home: Place,
}
/// How a harness is asked. Its adapter has it, and stands above this domain.
pub trait Reads: Sync {
    fn harness(&self) -> &'static str;
    /// The work that asks it for this account, or why there can't be any. It is bounded by `ANSWER_WAIT` and `OUTPUT_MAX`, and what is
    /// said there goes through [`Codex`] or [`Claude`].
    fn asks(&self, cx: &mut Cx<'_>, account: &Account) -> Result<On<Answer>, Refusal>;
}
/// Those that stand above this domain and that it asks. One of `engine::above::Above::others`.
pub struct AllAbove {
    reads: &'static [&'static dyn Reads],
}
impl AllAbove {
    pub const fn new(reads: &'static [&'static dyn Reads]) -> Self {
        Self { reads }
    }
}
fn reader(model: &Model, harness: &HarnessId) -> Option<&'static dyn Reads> {
    model.given::<AllAbove>().reads.iter().find(|it| it.harness() == harness.as_str()).copied()
}

/// Where the limits of a harness's accounts come from. As the user set it: both, unless they said otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Sources {
    #[serde(default = "is_on")]
    status_line: bool,
    #[serde(default = "is_on")]
    background: bool,
}
fn is_on() -> bool {
    true
}
const NONE: Sources = Sources { status_line: false, background: false };
/// What there is for each.
fn ways(harness: &HarnessId) -> Sources {
    match harness.as_str() {
        "claude" => Sources { status_line: true, background: true },
        "codex" => Sources { background: true, ..NONE },
        _ => NONE,
    }
}
fn sources(model: &Model, harness: &HarnessId) -> Sources {
    let ways = ways(harness);
    // (what a newer Deckhand wrote can be a no)
    let set = model[Usage].sources.find(harness).map_or(ways, |set| set.copied().unwrap_or(NONE));
    Sources { status_line: ways.status_line && set.status_line, background: ways.background && set.background }
}

/// This installation's own, so that nobody can tell anywhere else that two are one account.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Salt(Sha256);
impl std::fmt::Debug for Salt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<salt>")
    }
}

/// What this machine's window says of itself.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shows {
    is_visible: bool,
    usage: bool,
}

state! {
    pub struct Usage {
        known: Kept<SignIn, Known> = "usage_accounts",
        /// Only what the user set.
        sources: Kept<HarnessId, Sources> = "usage_sources",
        salt: Kept<(), Salt> = "usage_salt",
        /// In the user's order. It is there once somebody has said which there are.
        accounts: Live<(), Arc<Vec<Account>>>,
        /// Of each account that has limits.
        tries: Live<SignIn, Tries>,
        reading: Live<(), Reading>,
        local: Live<(), Local>,
        windows: Live<LinkId, Shows>,
        /// What each agent's status line said last. It says it again with each line that it draws.
        said: Live<AgentId, UsageFact>,
    }
}
#[derive(Debug)]
pub enum News {}

impl Domain for Usage {
    fn start(cx: &mut Cx<'_>) {
        // (somebody can have set the clock back: nothing was read later than now)
        let now = cx.now().wall;
        let off: Vec<_> = cx.model[Usage].known.iter().map(|(of, _)| of.harness.clone()).filter(|it| !sources(cx.model, it).status_line).collect();
        let can_merge = cx.model[Usage].salt.get(&()).is_some();
        cx.model[Usage].known.change_each(|of, known| {
            // Hashes made with a lost or unreadable salt no longer identify an account.
            if !can_merge {
                known.account = None;
            }
            known.read = known.read.min(now);
            known.named = known.named.map(|at| at.min(now));
            known.is_live &= !off.contains(&of.harness);
            known.reached = known.reached.filter(|until| *until > now);
            known.reached_at = known.reached_at.filter(|_| known.reached.is_some()).map(|at| at.min(now));
        });
        cx.model[Usage].known.remove_each(|_, known| matches!(known.is, UsageState::NotRead(_)) && known.reached.is_none());
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(settings::News::Window { link, hidden, shows_usage }) = news.of() {
            let shows = Shows { is_visible: !hidden, usage: !hidden && *shows_usage };
            if cx.model[Usage].windows.get(link) != Some(&shows) {
                cx.model[Usage].windows.insert(*link, shows);
            }
        }
        if let Some(links::News::Went(link)) = news.of()
            && cx.model[Usage].windows.get(link).is_some()
        {
            cx.model[Usage].windows.remove(link);
        }
        match news.of() {
            Some(activity::News::Saw { agent, seen }) => seen.facts.iter().for_each(|fact| match fact {
                Fact::Usage(fact) => says(cx, *agent, fact),
                Fact::QuotaExhausted(fact) => is_spent(cx, *agent, fact.resets),
                _ => {}
            }),
            Some(activity::News::Changed { agent, from, to }) => turns(cx, *agent, from, to),
            Some(activity::News::Gone(agent)) if cx.model[Usage].said.get(agent).is_some() => drop(cx.model[Usage].said.remove(agent)),
            _ => {}
        }
    }
    fn next(model: &Model, now: Now) -> Option<Moment> {
        when::next(model, now)
    }
    fn due(cx: &mut Cx<'_>) {
        when::due(cx);
    }
    fn check(model: &Model) {
        let its = &model[Usage];
        its.known.iter().for_each(|(_, known)| known.check());
        let accounts = its.accounts.get(&()).map_or(&[][..], |all| all);
        assert!(accounts.len() <= ACCOUNTS_MAX, "{} accounts", accounts.len());
        assert!(its.tries.iter().all(|(of, _)| accounts.iter().any(|it| it.of == *of)), "somebody would read an account that isn't there");
        let is_there = |account: &Account| its.known.get(&account.of).is_none_or(|known| known.home == account.home);
        assert!(accounts.iter().all(is_there), "what is known is of another account");
        if let Some(reading) = its.reading.get(&()).filter(|it| !it.is_void) {
            assert!(its.tries.get(&reading.of).is_some(), "the answer would be of an account that is gone");
            assert!(sources(model, &reading.of.harness).background, "a source is read that the user switched off");
            assert!(!is_unread(its, &reading.of), "an unreadable account is read");
        }
        assert!(its.known.iter().all(|(of, known)| !known.is_live || sources(model, &of.harness).status_line), "live numbers from a status line that is off");
        for provider in its.local.get(&()).iter().flat_map(|it| &it.sums.providers) {
            let [today, week, month] = provider.used.each_ref().map(|it| (it.turns, it.tokens));
            assert!(today.0 <= week.0 && week.0 <= month.0 && today.1 <= week.1 && week.1 <= month.1, "today is in the week, and that in the month");
        }
    }
}

// ---- the accounts

/// Which accounts there are, in the user's order: in place of what was said before. What was known of one that isn't among them goes, also
/// if another one is in its place.
pub fn accounts_are(cx: &mut Cx<'_>, mut accounts: Vec<Account>) {
    accounts.truncate(ACCOUNTS_MAX);
    let now = cx.now();
    let its = &mut cx.model[Usage];
    let is_there = |of: &SignIn, home: &Place| accounts.iter().any(|it| it.of == *of && it.home == *home);
    let before = its.accounts.get(&()).cloned().unwrap_or_default();
    let stays = |of: &SignIn| before.iter().find(|it| it.of == *of).is_some_and(|it| is_there(of, &it.home));
    its.known.remove_each(|of, known| !is_there(of, &known.home));
    its.tries.remove_each(|of, _| !stays(of));
    if let Some(reading) = its.reading.change(&()) {
        reading.is_void |= !stays(&reading.of);
    }
    for account in accounts.iter().filter(|it| ways(&it.of.harness) != NONE) {
        if its.tries.get(&account.of).is_none() {
            let tries = Tries::new(its.known.get(&account.of), now);
            its.tries.insert(account.of.clone(), tries);
        }
    }
    let pis = accounts.iter().filter(|it| it.of.harness.as_str() == Harness::Pi.name());
    let folders = pis.filter_map(|it| it.home.inside(Harness::Pi.chats_in())).collect();
    let mut local = its.local.get(&()).cloned().unwrap_or_else(|| Local::new(now.mono));
    local.is_at(folders);
    its.local.insert((), local);
    its.accounts.insert((), Arc::new(accounts));
    when::is_through(cx);
}
fn is_unread(its: &Usage, of: &SignIn) -> bool {
    matches!(its.known.find(of), Some(Err(_)))
}
fn expire_reached(its: &mut Usage, now: Wall) {
    its.known.change_each(|_, known| {
        known.reached = known.reached.filter(|until| *until > now);
        if known.reached.is_none() {
            known.reached_at = None;
        }
    });
    its.known.remove_each(|_, known| matches!(known.is, UsageState::NotRead(_)) && known.reached.is_none());
}
/// The one that an agent runs with, if that has limits.
fn account_of(model: &Model, agent: AgentId) -> Option<Account> {
    let (harness, account) = activity::signed_in(model, agent)?;
    let of = SignIn { harness: harness.clone(), folder: account.map(|it| it.folder.clone()) };
    let its = &model[Usage];
    its.tries.get(&of)?;
    its.accounts.get(&())?.iter().find(|it| it.of == of).cloned()
}

// ---- what is said of them

fn says(cx: &mut Cx<'_>, agent: AgentId, fact: &UsageFact) {
    let Some(account) = account_of(cx.model, agent).filter(|it| sources(cx.model, &it.of.harness).status_line) else { return };
    if is_unread(&cx.model[Usage], &account.of) {
        return;
    }
    // (each redraw says the same once more: that makes it no newer, or an idle tab would keep the background check away for ever)
    if cx.model[Usage].said.get(&agent) == Some(fact) {
        return;
    }
    let now = cx.now().wall;
    let its = &mut cx.model[Usage];
    its.said.insert(agent, fact.clone());
    let Some(live) = Said::of(fact) else { return };
    let known = Known::live(its.known.get(&account.of).cloned(), account.home, live, now);
    its.known.insert(account.of.clone(), known);
    its.tries.change(&account.of).expect("it has limits").problem = None;
}
/// (Of Claude Code it can be one model's limit alone, and its status line says how it is with the whole account.)
fn is_spent(cx: &mut Cx<'_>, agent: AgentId, resets: Option<Wall>) {
    let Some(account) = account_of(cx.model, agent).filter(|it| !ways(&it.of.harness).status_line) else { return };
    let now = cx.now().wall;
    let until = limits::spent_until(resets, now);
    let its = &mut cx.model[Usage];
    let hash = match its.known.find(&account.of) {
        Some(Err(_)) => return,
        None => {
            its.known.insert(account.of.clone(), Known::spent(account.home, now, until));
            return;
        }
        Some(Ok(known)) if !matches!(known.is, UsageState::Read(_) | UsageState::NotRead(_)) => return,
        Some(Ok(known)) => known.account.clone(),
    };
    let targets: Vec<_> = its
        .known
        .iter()
        .filter(|(of, known)| (*of == &account.of || hash.is_some() && of.harness == account.of.harness && known.account == hash) && matches!(known.is, UsageState::Read(_) | UsageState::NotRead(_)))
        .map(|(of, _)| of.clone())
        .collect();
    for of in targets {
        if let Some(known) = its.known.change(&of) {
            known.reached = known.reached.max(Some(until));
            known.reached_at = known.reached_at.max(Some(now));
        }
    }
}
/// A turn has used something. Whoever tells no status line is asked soon, also if it failed.
fn turns(cx: &mut Cx<'_>, agent: AgentId, from: &ActivityState, to: &ActivityState) {
    use ActivityState as A;
    let is_over = |it: &A| matches!(it, A::Idle(_) | A::Parked(_) | A::WaitingOnBackground(_));
    let has_ended = is_over(to) && matches!(from, A::Working(_) | A::NeedsUser(_));
    let Some(account) = account_of(cx.model, agent).filter(|it| has_ended && !ways(&it.of.harness).status_line) else { return };
    let now = cx.now().mono;
    cx.model[Usage].tries.change(&account.of).expect("it has limits").turn_ended(now);
}
/// What a harness answered when it was asked, or why it didn't. Then what was known stays.
fn answered(cx: &mut Cx<'_>, reading: &Reading, came: Result<Answer, Refusal>) {
    if is_unread(&cx.model[Usage], &reading.of) {
        return;
    }
    let now = cx.now().wall;
    let account = came.as_ref().ok().and_then(|answer| answer.account.as_ref()).and_then(|id| hashed(cx, id));
    let its = &mut cx.model[Usage];
    let home = its.accounts.get(&()).and_then(|all| all.iter().find(|it| it.of == reading.of)).expect("it is there still").home.clone();
    let why = match came {
        Ok(answer) => {
            let known = Known::answered(its.known.get(&reading.of).cloned(), home, answer, account, reading.began, now);
            let cleared = known.reached.is_none().then(|| known.account.clone()).flatten();
            its.known.insert(reading.of.clone(), known);
            if let Some(hash) = cleared {
                let siblings: Vec<_> = its
                    .known
                    .iter()
                    .filter(|(of, other)| {
                        *of != &reading.of
                            && of.harness == reading.of.harness
                            && other.account.as_deref() == Some(hash.as_str())
                            && other.reached.is_some()
                            && other.reached_at.is_none_or(|at| at < reading.began)
                    })
                    .map(|(of, _)| of.clone())
                    .collect();
                for of in siblings {
                    if let Some(other) = its.known.change(&of) {
                        other.reached = None;
                        other.reached_at = None;
                    }
                }
                its.known.remove_each(|_, known| matches!(known.is, UsageState::NotRead(_)) && known.reached.is_none());
            }
            None
        }
        Err(why) => Some(problem(&why)),
    };
    its.tries.change(&reading.of).expect("it is there still").problem = why;
}
/// Which account it is, so that nobody can read that out of it. `None`: this installation's salt can't be read, so no two are one.
fn hashed(cx: &mut Cx<'_>, id: &Words) -> Option<String> {
    let salt = match cx.model[Usage].salt.find(&()) {
        Some(salt) => salt.ok()?.clone(),
        None => {
            let new = Salt(cx.random_secret().reveal().parse().expect("32 random bytes in hex"));
            cx.model[Usage].salt.insert((), new.clone());
            new
        }
    };
    let Salt(Sha256(key)) = salt;
    let mut hash = Hmac::<sha2::Sha256>::new_from_slice(&key).expect("any length will do");
    hash.update(id.told().as_bytes());
    Some(hash.finalize().into_bytes()[..16].iter().map(|byte| format!("{byte:02x}")).collect())
}
/// In the words of whatever program that was, without anybody's address. `See` takes the folders out of it.
fn problem(why: &Refusal) -> Words {
    let words = why.message().split_whitespace().map(|word| if word.contains('@') { "…" } else { word });
    Words::new(limits::cut(&words.collect::<Vec<_>>().join(" "), PROBLEM_MAX))
}

// ---- what others ask

/// Until when no more of this account can be used: only if its harness says so, and that is no guess of ours by its shares.
/// `None`: it can, or nobody knows.
pub fn is_limit_reached(model: &Model, now: Now, of: &SignIn) -> Option<Wall> {
    let its = &model[Usage];
    let known = its.known.get(of)?;
    let newest = homes_of(its, known, &of.harness).into_iter().map(|(_, known)| known).max_by_key(|known| known.read).unwrap_or(known);
    newest.reached.filter(|until| *until > now.wall)
}
/// Whether a new tab's status line is to be Deckhand's ([`footer_at_start`]). What a tab is told that has it already doesn't change.
pub fn has_status_line(model: &Model, harness: &HarnessId) -> bool {
    sources(model, harness).status_line
}
/// All that is known of the same account: a second folder can be signed in to it.
fn homes_of<'a>(its: &'a Usage, known: &'a Known, harness: &HarnessId) -> Vec<(&'a SignIn, &'a Known)> {
    let is_same = |other: &Known| known.account.is_some() && other.account == known.account;
    its.known.iter().filter(|(of, other)| of.harness == *harness && is_same(other)).collect()
}

pub fn usage(see: &See<'_>) -> Option<UsageView> {
    see.model[Usage].accounts.get(&())?;
    let sums = see.model[Usage].local.get(&()).map(|local| local.sums.clone()).unwrap_or_default();
    // (what the user calls their helpers is nobody's elsewhere)
    let role = |(nth, role): (usize, &RoleUsage)| {
        let name = role.role.as_ref().map(|name| if see.is_elsewhere() { Line::cleaned(&format!("Role {nth}")) } else { name.clone() });
        RoleUsage { role: name, ..role.clone() }
    };
    let first = usize::from(sums.roles.first().is_some_and(|role| role.role.is_some()));
    Some(UsageView { rows: rows(see), roles: sums.roles.iter().enumerate().map(|(at, it)| role((at + first, it))).collect() })
}
fn rows(see: &See<'_>) -> Vec<UsageRow> {
    let its = &see.model[Usage];
    let accounts = its.accounts.get(&()).cloned().unwrap_or_default();
    let mut merged = vec![];
    let mut rows = vec![];
    for account in accounts.iter().filter(|it| sources(see.model, &it.of.harness) != NONE) {
        let known = its.known.get(&account.of);
        let hash = known.and_then(|it| it.account.as_ref()).map(|hash| (&account.of.harness, hash));
        let homes = known.map(|it| homes_of(its, it, &account.of.harness)).unwrap_or_default();
        if homes.len() > 1 {
            if merged.contains(&hash) {
                continue;
            }
            merged.push(hash);
        }
        let same = |of: &SignIn| *of == account.of || homes.iter().any(|(other, _)| *other == of);
        let (winner, newest) = homes.iter().copied().max_by_key(|(_, it)| it.read).map_or((&account.of, known), |(of, it)| (of, Some(it)));
        rows.push(row(see, account, winner, newest, &same));
    }
    rows.extend(local_rows(see));
    // (any account, plan, credit, model or limit name can carry a path on this machine)
    see.all(rows)
}
/// `same`: those that this row is of, too. `winner`: the home whose read supplied `known`.
fn row(see: &See<'_>, account: &Account, winner: &SignIn, known: Option<&Known>, same: &dyn Fn(&SignIn) -> bool) -> UsageRow {
    let its = &see.model[Usage];
    let reads = |of: &SignIn| its.reading.get(&()).is_some_and(|it| it.of == *of && !it.is_void);
    let refreshing = its.tries.iter().any(|(of, tries)| same(of) && (tries.is_wanted || reads(of)));
    let limits = known.filter(|it| matches!(it.is, UsageState::Read(_))).map(Known::shown);
    UsageRow {
        harness: account.of.harness.clone(),
        state: known.map_or(UsageState::NotRead(NothingMore {}), |it| it.is.clone()),
        refreshing,
        limit_reached: known.is_some_and(|it| it.reached.is_some()),
        at: known.filter(|it| !matches!(it.is, UsageState::NotRead(_))).map(|it| it.read),
        account: account.name.clone(),
        provider: None,
        plan: known.and_then(|it| it.plan.clone()),
        limits,
        credits: known.and_then(|it| it.credits.clone()),
        today: None,
        week: None,
        month: None,
        models: None,
        context: None,
        problem: its.tries.get(winner).and_then(|it| shown(see, it.problem.as_ref()?)),
    }
}
/// Elsewhere it is only said that there is one: it is whatever a program printed on this machine.
fn shown(see: &See<'_>, problem: &Words) -> Option<Line> {
    Some(if see.is_elsewhere() { Line::cleaned("It couldn't be read. This machine's window says why.") } else { see.line(problem) })
}
/// What Pi used, one row for each provider.
fn local_rows(see: &See<'_>) -> Vec<UsageRow> {
    let Some(local) = see.model[Usage].local.get(&()) else { return vec![] };
    let row = |provider: &sums::Provider| {
        let [today, week, month] = provider.used.clone().map(Some);
        UsageRow {
            harness: HarnessId::new(Harness::Pi.name()).expect("a name"),
            state: UsageState::Read(NothingMore {}),
            refreshing: local.is_wanted || local.is_read(),
            limit_reached: false,
            at: local.read,
            account: None,
            provider: Some(provider.name.clone()),
            plan: None,
            limits: None,
            credits: None,
            today,
            week,
            month,
            models: Some(provider.models.clone()),
            context: None,
            problem: local.problem.as_ref().and_then(|why| shown(see, why)),
        }
    };
    local.sums.providers.iter().map(row).collect()
}
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    let row = |harness: &str| {
        let harness = HarnessId::new(harness).expect("a name");
        let Sources { status_line, background } = sources(see.model, &harness);
        UsageSourceRow { harness, status_line, background }
    };
    view.usage_sources = ["claude", "codex"].map(row).into();
}

// ---- the commands

/// Nobody waits for more than one round: whoever asks while it is on hears its end.
#[derive(Debug, Clone, Copy, PartialEq)]
struct AllRead;
#[derive(Debug, Clone, PartialEq)]
struct Refreshed;
impl Handle<Usage> for UsageRefresh {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<UsageReply> {
        let accounts = cx.model[Usage].accounts.get(&()).cloned().unwrap_or_default();
        let mut is_any = false;
        for account in accounts.iter().filter(|it| when::can_be_read(cx.model, it)).collect::<Vec<_>>() {
            cx.model[Usage].tries.change(&account.of).expect("it has limits").is_wanted = true;
            is_any = true;
        }
        if let Some(local) = cx.model[Usage].local.change(&()).filter(|it| !it.folders.is_empty()) {
            local.is_wanted = true;
            is_any = true;
        }
        if !is_any {
            return Err(when::nobody_reads());
        }
        cx.wait(on::end_of::<AllRead>(&"usage", REFRESH_WAIT), Refreshed)
    }
}
impl Step for Refreshed {
    type Came = AllRead;
    type Reply = UsageReply;
    /// If it took too long, they hear what is known by then: the rows say which are still read.
    fn go_on(self, cx: &mut Cx<'_>, _: Result<AllRead, Refusal>) -> Outcome<UsageReply> {
        Ok(UsageReply { items: rows(&cx.see()) }.into())
    }
}
impl Handle<Usage> for UsageSetSources {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let Self { harness, status_line, background } = self;
        let ways = ways(&harness);
        let cant = |what: &str| Err(Refusal::new(ErrorCode::Unsupported, format!("Deckhand can't read the usage of {harness} {what}.")));
        if status_line.is_some() && !ways.status_line {
            return cant("from its status line");
        }
        if background.is_some() && !ways.background {
            return cant("in the background");
        }
        let now = sources(cx.model, &harness);
        let set = Sources { status_line: status_line.unwrap_or(now.status_line), background: background.unwrap_or(now.background) };
        let its = &mut cx.model[Usage];
        its.sources.let_go_of(|it| it == Some(&harness));
        its.sources.insert(harness.clone(), set);
        // What a source that is off still says counts for nothing. What it said before is true, with its age.
        if !set.background {
            its.tries.change_each(|of, tries| tries.is_wanted &= of.harness != harness);
            if let Some(reading) = its.reading.change(&()) {
                reading.is_void |= reading.of.harness == harness;
            }
        }
        if !set.status_line {
            its.known.change_each(|of, known| known.is_live &= of.harness != harness);
        }
        when::is_through(cx);
        Ok(Done {}.into())
    }
}
