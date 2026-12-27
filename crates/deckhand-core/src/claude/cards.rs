//! Claude's private lists. Activity owns all starts and ends; the sixteen cards are only a view of its task rows.

use super::Claude;
use crate::{activity, engine::Cx, views::See};
use deckhand_protocol::{
    activity::{Activity, HOOK_MAX_MS, Seen},
    agent::{Fact, TaskBeganFact, TaskKind, TaskRow, Todo, TodoFact, TodoState},
    command::agents::{PanelChip, PanelRow, Tone},
    id::{AgentId, TaskId},
    number::Count,
    text::Line,
    view::{AgentPanel, AgentTab},
};
use std::collections::{BTreeMap, BTreeSet};

const VISIBLE: usize = 16;
const TODOS: usize = 100;

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Cards {
    main: Vec<Todo>,
    list_at: u64,
    tasks: Vec<Item>,
    /// When space runs out, keep the newest discarded deletion as a barrier to late creations.
    forgotten_at: u64,
    details: BTreeMap<TaskId, Details>,
    cleared: BTreeSet<TaskId>,
    submitted: u64,
    rev: Count,
}
#[derive(Debug, Clone, PartialEq)]
struct Item {
    id: Line,
    at: u64,
    // Until no hook can still recreate it, or another task needs the space.
    todo: Option<Todo>,
}
#[derive(Debug, Clone, Default, PartialEq)]
struct Details {
    steps: usize,
    recent: BTreeSet<u64>,
    tool: Option<(u64, Line)>,
    todos: Vec<PanelChip>,
    list_at: u64,
    schedule: Option<Line>,
}

pub(super) fn heard(cx: &mut Cx<'_>, agent: AgentId, seen: &Seen) {
    let changes =
        |fact: &Fact| matches!(fact, Fact::TurnBegan(_) | Fact::TaskBegan(_) | Fact::Tasks(_) | Fact::TaskEnded(_) | Fact::TaskOutput(_) | Fact::SubagentAsked(_) | Fact::Todo(_) | Fact::Todos(_));
    if !seen.facts.iter().any(changes) {
        return;
    }
    let mut cards = cx.model[Claude].cards.get(&agent).cloned().unwrap_or_default();
    let Some(record) = activity::record(cx.model, agent) else { return };
    let now = cx.now().mono.0;
    let at = seen.began.map_or(now, |it| it.get().min(now));
    cards.tasks.retain(|item| item.todo.is_some() || now.saturating_sub(item.at) <= HOOK_MAX_MS * 1_000_000);
    cards.details.retain(|id, _| record.tasks().any(|task| task.task == *id));
    for (i, fact) in seen.facts.iter().enumerate() {
        cards.saw(record, at + i as u64, fact);
    }
    cards.rev = cards.rev.plus(1);
    cx.model[Claude].cards.insert(agent, cards);
}
impl Cards {
    fn saw(&mut self, record: &Activity, at: u64, fact: &Fact) {
        match fact {
            Fact::TurnBegan(_) if at > self.submitted => {
                self.submitted = at;
                self.cleared = record.tasks().filter(|row| row.ended.is_some()).map(|row| row.task).collect();
            }
            Fact::Todos(list) => {
                if let Some(name) = &list.subagent {
                    let Some(task) = record.task(name) else { return };
                    let details = self.details.entry(task).or_default();
                    if at > details.list_at {
                        details.list_at = at;
                        details.todos = chips(&list.todos);
                    }
                } else if at > self.list_at {
                    self.list_at = at;
                    self.main = list.todos.iter().take(TODOS).cloned().collect();
                    self.tasks.retain(|item| item.at > at);
                }
            }
            Fact::Todo(update) if at >= self.list_at => self.update(at, update),
            Fact::TaskOutput(it) => {
                let Some((task, tool)) = record.task(&it.task).zip(it.tool.as_ref()) else { return };
                let details = self.details.entry(task).or_default();
                if details.recent.insert(at) {
                    details.steps = details.steps.saturating_add(1);
                    if details.recent.len() > 64 {
                        details.recent.pop_first();
                    }
                }
                if details.tool.as_ref().is_none_or(|(was, _)| *was < at) {
                    details.tool = Some((at, tool.clone()));
                }
            }
            Fact::TaskBegan(it) => self.schedule(record, it),
            Fact::Tasks(it) => it.running.iter().for_each(|task| self.schedule(record, task)),
            _ => {}
        }
    }
    fn schedule(&mut self, record: &Activity, it: &TaskBeganFact) {
        if let Some((id, schedule)) = record.task(&it.task).zip(it.schedule.as_ref()) {
            let repeats = if it.recurring == Some(true) { " · repeats" } else { "" };
            self.details.entry(id).or_default().schedule = Some(Line::cleaned(&format!("{schedule}{repeats}")));
        }
    }
    fn update(&mut self, at: u64, it: &TodoFact) {
        let item = match self.tasks.iter().position(|item| item.id == it.todo) {
            Some(i) => &mut self.tasks[i],
            None if at <= self.forgotten_at => return,
            None => {
                if self.tasks.len() >= TODOS {
                    let oldest = self.tasks.iter().enumerate().filter(|(_, item)| item.todo.is_none()).min_by_key(|(_, item)| item.at);
                    let Some((i, _)) = oldest else { return };
                    self.forgotten_at = self.forgotten_at.max(self.tasks.remove(i).at);
                }
                let todo = Todo { text: Line::cleaned(""), doing: None, state: TodoState::Pending };
                self.tasks.push(Item { id: it.todo.clone(), at: 0, todo: Some(todo) });
                self.tasks.last_mut().expect("just added")
            }
        };
        if it.removed == Some(true) {
            item.at = item.at.max(at);
            item.todo = None;
        }
        let Some(todo) = &mut item.todo else { return };
        if let Some(name) = &it.text
            && (todo.text.as_str().is_empty() || at > item.at)
        {
            todo.text = name.clone();
        }
        if at > item.at {
            item.at = at;
            if let Some(state) = it.state {
                todo.state = state;
            }
            if it.doing.is_some() {
                todo.doing = it.doing.clone();
            }
        }
    }
    pub(super) fn check(&self) {
        assert!(self.tasks.len() <= TODOS && self.main.len() <= TODOS);
        assert!(self.details.values().all(|it| it.todos.len() <= TODOS && it.steps >= it.recent.len()));
    }
}

/// Count the whole list but keep only what fits under a running card. The count stays after it ends.
fn chips(todos: &[Todo]) -> Vec<PanelChip> {
    const SHOWN: usize = 8;
    if todos.is_empty() {
        return vec![];
    }
    let done = todos.iter().filter(|it| it.state == TodoState::Done).count();
    let mut chips = vec![PanelChip { label: Line::cleaned(&format!("Todos {done}/{}", todos.len())), tone: None }];
    for it in todos.iter().take(SHOWN) {
        let (tone, text) = match it.state {
            TodoState::Done => (Tone::Success, &it.text),
            TodoState::Working => (Tone::Accent, it.doing.as_ref().unwrap_or(&it.text)),
            TodoState::Pending => (Tone::Neutral, &it.text),
        };
        chips.push(PanelChip { label: text.clone().cut(200), tone: Some(tone) });
    }
    if todos.len() > SHOWN {
        chips.push(PanelChip { label: Line::cleaned(&format!("+{} more", todos.len() - SHOWN)), tone: None });
    }
    chips
}

pub(super) fn show(see: &See<'_>, tab: &mut AgentTab) {
    let Some(record) = activity::record(see.model, tab.agent) else { return };
    let cards = see.model[Claude].cards.get(&tab.agent);
    if let Some(cards) = cards {
        let shared = cards.tasks.iter().filter_map(|item| item.todo.as_ref()).filter(|todo| !todo.text.as_str().is_empty());
        let todos: Vec<_> = cards.main.iter().chain(shared).take(TODOS).cloned().collect();
        if !todos.is_empty() {
            tab.todos = Some(see.all(todos));
        }
    }
    for (subagents, name) in [(true, "Subagents"), (false, "Background")] {
        let mut tasks: Vec<_> = record.tasks().filter(|row| (row.kind == TaskKind::Subagent) == subagents && !cards.is_some_and(|it| it.cleared.contains(&row.task))).collect();
        if tasks.is_empty() {
            continue;
        }
        tasks.sort_by_key(|it| it.ended.is_some());
        let running = tasks.iter().filter(|it| it.ended.is_none()).count();
        let more = if running > VISIBLE { format!(" · +{} more running", running - VISIBLE) } else { String::new() };
        let heading = if subagents { "" } else { " · as of the last report" };
        let title = Line::cleaned(&format!("{name} · {running} running{more}{heading}"));
        let rows = tasks.into_iter().take(VISIBLE).map(|task| row(task, cards.and_then(|cards| cards.details.get(&task.task)))).collect();
        let rev = cards.map_or(Count::default(), |cards| cards.rev);
        tab.panels.get_or_insert_default().push(see.all(AgentPanel { panel: Line::cleaned(&name.to_lowercase()), title, rev, rows }));
    }
}
fn row(task: &TaskRow, details: Option<&Details>) -> PanelRow {
    let mut parts = vec![];
    if let Some(details) = details {
        if let Some((_, tool)) = &details.tool {
            let steps = if details.steps == 1 { "1 step".into() } else { format!("{} steps", details.steps) };
            parts.push(if task.ended.is_some() { steps } else { format!("{tool} · {steps}") });
        }
        if let Some(schedule) = &details.schedule {
            parts.push(schedule.to_string());
        }
    }
    let chips = details.filter(|it| !it.todos.is_empty()).map(|it| if task.ended.is_some() { it.todos[..1].to_vec() } else { it.todos.clone() });
    let subtitle = (!parts.is_empty()).then(|| Line::cleaned(&parts.join(" · ")));
    let tone = if task.ended.is_none() { Tone::Accent } else { Tone::Success };
    PanelRow {
        id: Line::cleaned(&task.task.to_string()),
        text: task.title.clone(),
        subtitle,
        tone: Some(tone),
        started: Some(task.started),
        ended: task.ended,
        title: None,
        badge: None,
        indent: None,
        heading: None,
        collapsed: None,
        group: None,
        copy: None,
        opens: None,
        chips,
        actions: None,
        progress: None,
        progress_tone: None,
        cost: None,
        details: None,
    }
}
