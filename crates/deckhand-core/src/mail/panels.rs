//! What an agent's integration shows beside its conversation: panels of rows, with buttons.
//!
//! - **A panel is of the link that set it, and goes with it.** Nothing of it is stored: whoever connects shows it again. No other link of the
//!   same agent takes it away.
//! - **What the user presses is what they saw.** They say of which revision that is. A row's own time goes by, and its text with it. But if what it
//!   is called is another since then (its title, or without one its text), or what a click on it does, or any of its buttons, or if it is gone,
//!   they are refused with `stale`.
//! - **A press is one call to that link,** and as long as that lasts its integration can open one file for it (`opens`). Only to that one
//!   whoever pressed is taken, and never to a file that the agent opens beside it, or later.
//! - A row that isn't one refuses the whole panel, and the one before stays. So does one that does something and is called nothing: nobody
//!   would know to what. A text that is too long to be shown is cut.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use deckhand_files::secrets::{self, Begins};
use deckhand_protocol::{
    agent::IntegrationAbility,
    caller::Caller,
    command::{
        agents::{PanelAction, PanelActionReply, PanelDetails, PanelRemove, PanelRow, PanelRowAction, PanelSet},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, TabId},
    limits::LINE_CHARS_MAX,
    message::{CallWhat, UsePanel},
    number::Count,
    text::{Line, Text},
    view::AgentPanel,
};

use super::{Mail, cleaned, find, in_its_tab, is_name, line, next, refuse};
use crate::{
    engine::{Cx, GivenUp, Handle, LinkId, Outcome, Step, Warning, on},
    limits::{ANSWER_BYTES_MAX, PANEL_ROWS_MAX, PANELS_MAX},
    model::Model,
    sessions::Sessions,
    views::See,
};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Panel {
    link: LinkId,
    /// Its first revision: they stand in the order in which their agent began to show them.
    first: Count,
    rev: Count,
    title: Line,
    rows: Arc<Vec<PanelRow>>,
    /// Since which revision each row does what it does now.
    since: Arc<BTreeMap<Line, Count>>,
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Press {
    agent: AgentId,
    link: LinkId,
    /// The file that was opened for it.
    file: Option<TabId>,
}
/// What whoever looks at a row knows it by.
fn called(row: &PanelRow) -> &Line {
    row.title.as_ref().unwrap_or(&row.text)
}
/// All that a click on a row can do, and of what.
fn does(row: &PanelRow) -> (&Line, bool, &[PanelRowAction]) {
    (called(row), row.opens == Some(true), row.actions.as_deref().unwrap_or_default())
}
/// It does something, and nobody can say to what.
fn is_nameless(row: &PanelRow) -> bool {
    let (called, opens, actions) = does(row);
    called.as_str().is_empty() && (opens || !actions.is_empty())
}

// ---- a row, as it is shown

const NAME_BYTES_MAX: usize = 64;
const COPY_BYTES_MAX: usize = 160;
/// What there is room for: chips and buttons of a row, skills in its card, and how far it is indented.
const EACH_MAX: usize = 6;
const SKILLS_MAX: usize = 8;
const INDENT_MAX: u8 = 2;

fn cut(it: &mut Line, most: usize) {
    *it = line(it).cut(most);
}
/// The beginning of what somebody was to do.
fn begins(text: &str) -> Text {
    let all = cleaned(text);
    let lines = all.lines().take(120).collect::<Vec<_>>().join("\n");
    Text::new(&lines[..lines.floor_char_boundary(4 << 10)]).expect("it is short")
}
/// The last lines of what somebody printed.
fn ends(text: &str) -> Text {
    let from = text.ceil_char_boundary(text.len().saturating_sub(64 << 10));
    let begins = if from == 0 { Begins::There } else { Begins::Cut };
    Text::new(cleaned(&secrets::last_lines(&text[from..], begins, 15, 2 << 10))).expect("it is short")
}
fn checked(mut row: PanelRow) -> Result<PanelRow, Refusal> {
    let bad = |why: &str| refuse(format!("The row `{}` {why}", row.id));
    if !is_name(&row.id, NAME_BYTES_MAX, "-_.:") || row.group.as_ref().is_some_and(|it| !is_name(it, NAME_BYTES_MAX, "-_.:")) {
        return bad(&format!("needs an `id`, and a `group` if it has one, of at most {NAME_BYTES_MAX} letters, digits and - _ . :"));
    }
    if row.copy.as_ref().is_some_and(|it| it.as_str().len() > COPY_BYTES_MAX) {
        return bad(&format!("has more to copy than {COPY_BYTES_MAX} bytes."));
    }
    // (somebody pastes it: nothing else of it changes, not even its spaces. What stands for its secrets can be longer than a line may be)
    if let Some(it) = &mut row.copy {
        let all = cleaned(it.as_str());
        *it = Line::of(&all[..all.floor_char_boundary(LINE_CHARS_MAX)]).expect("it is short").cut(COPY_BYTES_MAX);
    }
    let (chips, actions) = (row.chips.as_ref().map_or(0, Vec::len), row.actions.as_deref().unwrap_or_default());
    if chips > EACH_MAX || actions.len() > EACH_MAX || row.details.as_ref().and_then(|it| it.skills.as_ref()).is_some_and(|it| it.len() > SKILLS_MAX) {
        return bad(&format!("has more than {EACH_MAX} chips or actions, or {SKILLS_MAX} skills."));
    }
    let names: BTreeSet<_> = actions.iter().map(|it| &it.id).collect();
    if names.len() < actions.len() || !names.iter().all(|it| is_name(it, 32, "-_")) {
        return bad("needs an `id` of its own for each action, of at most 32 letters, digits, - and _.");
    }
    if row.indent.is_some_and(|it| it > INDENT_MAX) || row.progress.is_some_and(|it| it > 100) || row.started.zip(row.ended).is_some_and(|(started, ended)| ended < started) {
        return bad(&format!("is indented by more than {INDENT_MAX}, is more than 100 per cent done, or ends before it begins."));
    }
    let labels = row.chips.iter_mut().flatten().map(|it| &mut it.label).chain(row.actions.iter_mut().flatten().map(|it| &mut it.label));
    let mut says = true;
    for label in labels {
        cut(label, 48);
        says &= !label.as_str().is_empty();
    }
    if !says {
        return refuse(format!("The row `{}` has a chip or an action without a label.", row.id));
    }
    cut(&mut row.text, 160);
    for (it, most) in [(&mut row.title, 128), (&mut row.subtitle, 240), (&mut row.badge, 32), (&mut row.cost, 24)] {
        // (one that says nothing is as if there were none)
        *it = it.take().map(|it| line(&it).cut(most)).filter(|it| !it.as_str().is_empty());
    }
    if is_nameless(&row) {
        return refuse(format!("The row `{}` does something, so it needs a `title` or a `text`.", row.id));
    }
    row.actions.iter_mut().flatten().filter_map(|it| it.prompt.as_mut()).for_each(|it| cut(it, 80));
    if let Some(it) = &mut row.details {
        it.task = it.task.take().map(|text| begins(text.as_str()));
        it.output = it.output.take().map(|text| ends(text.as_str()));
        it.skills.iter_mut().flatten().chain(&mut it.thinking).for_each(|it| cut(it, 48));
    }
    Ok(row)
}
/// No row of an agent's can be called that.
const MORE: &str = "+more";
/// In the place of so many that there is no room for.
fn more(n: usize) -> PanelRow {
    serde_json::from_value(serde_json::json!({ "id": MORE, "text": format!("+{n} more") })).expect("a row")
}
/// How many of these are its agent's.
fn count(rows: &[PanelRow]) -> usize {
    rows.iter().filter(|row| row.id.as_str() != MORE).count()
}

// ---- its integration

/// The next number of this core's, of a panel or a press.
fn number(cx: &mut Cx<'_>) -> Count {
    let now = cx.now();
    let last = &mut cx.model[Mail].last;
    let number = next(last.get(&()).copied().unwrap_or_default(), now);
    last.insert((), number);
    number
}
/// The link that has panels: whoever asks, if it says that it has any.
fn its_link(cx: &Cx<'_>) -> Result<LinkId, Refusal> {
    let link = cx.link().filter(|_| cx.can(IntegrationAbility::Panels));
    link.ok_or_else(|| Refusal::new(ErrorCode::Unsupported, "Only an integration that says it has `panels` sets one, or removes it: it is asked what a click does."))
}
impl Handle<Mail> for PanelSet {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (agent, link, Self { panel, rows, title }) = (in_its_tab(cx)?, its_link(cx)?, self);
        if !is_name(&panel, NAME_BYTES_MAX, "-_.:") {
            return refuse(format!("`panel` is a name of at most {NAME_BYTES_MAX} letters, digits and - _ . :"));
        }
        let its = &cx.model[Mail].panels;
        let others = || its.iter().filter(|((whose, name), _)| *whose == agent && *name != panel).map(|(_, it)| count(&it.rows));
        if others().count() >= PANELS_MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, format!("You show {PANELS_MAX} panels already. Remove one first.")));
        }
        // (all of them, also those that there is no room for)
        let mut rows = rows.into_iter().map(checked).collect::<Result<Vec<_>, _>>()?;
        if rows.iter().map(|row| &row.id).collect::<BTreeSet<_>>().len() < rows.len() {
            return refuse("Two rows have the same `id`.");
        }
        let (room, all) = (PANEL_ROWS_MAX.saturating_sub(others().sum()), rows.len());
        rows.truncate(room);
        rows.extend((all > room).then(|| more(all - room)));
        let mut title = title.unwrap_or_else(|| panel.clone());
        cut(&mut title, 128);
        let before = its.get(&(agent, panel.clone())).cloned();
        if before.as_ref().is_some_and(|it| it.link == link && it.title == title && *it.rows == rows) {
            return Ok(Done {}.into());
        }
        let rev = number(cx);
        let since = |row: &PanelRow| {
            let before = before.as_ref().filter(|it| it.link == link)?;
            before.rows.iter().find(|it| it.id == row.id).filter(|it| does(it) == does(row)).map(|_| before.since[&row.id])
        };
        let since = rows.iter().map(|row| (row.id.clone(), since(row).unwrap_or(rev))).collect();
        let first = before.as_ref().map_or(rev, |it| it.first);
        cx.model[Mail].panels.insert((agent, panel), Panel { link, first, rev, title, rows: rows.into(), since: Arc::new(since) });
        Ok(Done {}.into())
    }
}
impl Handle<Mail> for PanelRemove {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (key, link) = ((in_its_tab(cx)?, self.panel), its_link(cx)?);
        // (one that another link shows isn't there for this one, just as if it were gone)
        if cx.model[Mail].panels.get(&key).is_some_and(|it| it.link == link) {
            cx.model[Mail].panels.remove(&key);
        }
        Ok(Done {}.into())
    }
}
/// Nobody is there any more who could say what a click does.
pub(super) fn go(cx: &mut Cx<'_>, which: impl Fn(AgentId, LinkId) -> bool) {
    cx.model[Mail].panels.remove_each(|(agent, _), it| which(*agent, it.link));
}

// ---- the user

/// What they pressed, if it is still what they saw.
fn pressed<'a>(it: &PanelAction, model: &'a Model, agent: AgentId) -> Result<(&'a Panel, &'a PanelRow, Option<&'a PanelRowAction>), Refusal> {
    let panel = model[Mail].panels.get(&(agent, it.panel.clone()));
    let is_as_seen = |panel: &&Panel| panel.since.get(&it.row).is_some_and(|since| (*since..=panel.rev).contains(&it.rev));
    let seen = panel.filter(is_as_seen).and_then(|panel| Some((panel, panel.rows.iter().find(|row| row.id == it.row)?)));
    let (panel, row) = seen.ok_or_else(|| Refusal::new(ErrorCode::Stale, "This row has changed or is gone since you saw it, so nothing was done."))?;
    let Some(name) = &it.action else {
        return if row.opens == Some(true) { Ok((panel, row, None)) } else { refuse("A click on this row does nothing.") };
    };
    let action = row.actions.iter().flatten().find(|action| action.id == *name);
    action.map_or_else(|| refuse("This row has no such action."), |action| Ok((panel, row, Some(action))))
}
/// What an agent wrote, inside marks that it can't close itself.
fn quoted(text: &Line) -> String {
    format!("“{}”", text.as_str().replace(['“', '”', '"'], ""))
}
impl Handle<Mail> for PanelAction {
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let agent = find(cx, self.agent).ok()?;
        let (panel, row, action) = pressed(self, cx.model, agent).ok()?;
        let action = action.filter(|it| it.asks_first == Some(true))?;
        let of = called(row);
        Some(Warning::new(
            &(agent, &self.panel, &row.id, of, &action.id),
            format!("This does {} to {}, as the agent calls them in its panel {}.", quoted(&action.label), quoted(of), quoted(&panel.title)),
        ))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        let whose = find(cx, self.agent).map_or_else(|_| "an agent".into(), |agent| agent.to_string());
        format!("Press {} of {} in the panel {} of {whose}.", self.action.as_ref().map_or("the row".into(), quoted), quoted(&self.row), quoted(&self.panel))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PanelActionReply> {
        let agent = find(cx, self.agent)?;
        let (panel, _, action) = pressed(&self, cx.model, agent)?;
        let link = panel.link;
        let text = self.text.filter(|text| !text.as_str().trim().is_empty());
        match (&text, action.is_some_and(|it| it.prompt.is_some())) {
            (None, true) => return refuse("This action wants a text."),
            (Some(_), false) => return refuse("This action takes no text."),
            (Some(text), _) if text.as_str().len() > ANSWER_BYTES_MAX => return refuse(format!("The text is too long: {ANSWER_BYTES_MAX} bytes at most.")),
            _ => {}
        }
        let press = number(cx);
        cx.model[Mail].presses.insert(press, Press { agent, link, file: None });
        let call = UsePanel { panel: self.panel, row: self.row, press, action: self.action, text };
        cx.wait(on::call(Some(link), CallWhat::Panel(call)), Pressed { press })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Pressed {
    press: Count,
}
impl Step for Pressed {
    type Came = Done;
    type Reply = PanelActionReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<PanelActionReply> {
        came.map_err(|why| its_own(&why))?;
        let press = cx.model[Mail].presses.remove(&self.press);
        // (the tab can be closed by now)
        Ok(PanelActionReply { tab: press.and_then(|it| it.file).filter(|tab| cx.model[Sessions].tab(*tab).is_ok()) }.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        cx.model[Mail].presses.remove(&self.press);
    }
}
/// Why it didn't do that, in its words and nothing beside them. **An integration doesn't name a setting of Deckhand's:** the user would be
/// offered to change that, and what a refusal with one says is taken for Deckhand's own sentence, and told a browser as it is (`See::refusal`).
fn its_own(why: &Refusal) -> Refusal {
    Refusal::new(if why.code().liftable() { ErrorCode::Unsupported } else { why.code() }, why.message())
}
/// **Whoever shows a file for a press says so here** (`FileShow::press`), in the unit in which its tab is there: whoever pressed is taken to
/// that tab, once this press is answered. Only the integration that was asked can say it, only until it answers, and of one file: else
/// it is `stale`.
pub fn opens(cx: &mut Cx<'_>, press: Count, tab: TabId) -> Result<(), Refusal> {
    let link = cx.link();
    let is_its = |it: &&Press| matches!(cx.caller, Caller::Agent { agent, .. } if *agent == it.agent) && link == Some(it.link) && it.file.is_none();
    if cx.model[Mail].presses.get(&press).filter(is_its).is_none() {
        return Err(Refusal::new(ErrorCode::Stale, "Nobody waits for a file with this `press`: it was answered, or has a file already."));
    }
    if cx.at().1 != Some(cx.model[Sessions].tab(tab)?.session) {
        return refuse("The file for a `press` is shown in your own session.");
    }
    cx.model[Mail].presses.change(&press).expect("just seen").file = Some(tab);
    Ok(())
}

// ---- who is shown what

pub(super) fn shown(see: &See<'_>, agent: AgentId) -> Vec<AgentPanel> {
    // (as `activity` has it: a plugin is told nothing of what is said in a conversation)
    let is_told_all = !matches!(see.who, Caller::Plugin { .. });
    let row = |row: &PanelRow| {
        let details = row.details.clone().filter(|_| is_told_all).map(|it| PanelDetails { folder: it.folder.and_then(|it| see.here(it)), worktree: it.worktree.and_then(|it| see.here(it)), ..it });
        PanelRow { details, ..row.clone() }
    };
    let mut its: Vec<_> = see.model[Mail].panels.iter().filter(|((whose, _), _)| *whose == agent).collect();
    its.sort_by_key(|(_, it)| it.first);
    its.into_iter().map(|((_, name), it)| see.all(AgentPanel { panel: name.clone(), title: it.title.clone(), rev: it.rev, rows: it.rows.iter().map(row).collect() })).collect()
}
pub(super) fn check(model: &Model) {
    let its = &model[Mail];
    let last = its.last.get(&()).copied().unwrap_or_default();
    let mut rows = BTreeMap::<_, (usize, usize)>::new();
    for ((agent, name), panel) in its.panels.iter() {
        assert!(model.engine.links().any(|(link, _)| *link == panel.link), "the panel {name} of {agent} has nobody who could say what a click does");
        assert!(panel.rev <= last && panel.since.values().all(|since| *since <= panel.rev), "the panel {name} of {agent} is newer than it can be");
        assert!(panel.rows.iter().map(|row| &row.id).collect::<BTreeSet<_>>() == panel.since.keys().collect(), "a row of the panel {name} of {agent} is without its revision");
        for row in panel.rows.iter() {
            assert!(row.title.as_ref().is_none_or(|it| !it.as_str().is_empty()) && !is_nameless(row), "a row of the panel {name} of {agent} is called nothing");
            assert!(row.copy.as_ref().is_none_or(|it| it.as_str().len() <= COPY_BYTES_MAX), "a row of the panel {name} of {agent} has more to copy than may be");
        }
        let all = rows.entry(agent).or_default();
        // (and one that says how many there are more)
        *all = (all.0 + 1, all.1 + count(&panel.rows));
        assert!(all.0 <= PANELS_MAX && all.1 <= PANEL_ROWS_MAX, "{agent} shows more than there is room for");
    }
    assert!(its.presses.iter().all(|(press, _)| *press <= last), "a press has a number that nobody gave it");
}
