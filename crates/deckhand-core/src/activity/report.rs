//! `agent.report`: what an integration saw, and what its agent hears in return.

use deckhand_protocol::{
    activity::Report,
    agent::{ContextUse, Fact},
    caller::Caller,
    command::agents::{AgentReport, AgentStart, ReportReply},
    error::{ErrorCode, Refusal},
    id::AgentId,
    number::Serial,
    text::Text,
};

use super::{News, agents, news};
use crate::{
    engine::{Cx, Handle, Outcome},
    model::Model,
    policy,
    tables::TOLD_AT_START,
};

impl Handle for AgentReport {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ReportReply> {
        let Self { facts, began, takes_news } = self;
        let who = if let Caller::Agent { agent, .. } = cx.caller { cx.model.activity.agents.get(agent).map(|_| *agent) } else { None };
        let agent = who.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Deckhand doesn't know this agent any more."))?;
        let context = saw(cx, agent, facts, began);
        let title = cx.model.activity.agents.get(&agent).and_then(|row| row.title_for_its_harness());
        let news = (takes_news == Some(true)).then(|| news::for_hook(cx, agent)).filter(|news| !news.is_empty());
        Ok(ReportReply { title, status_line: None, news, context }.into())
    }
}
/// What whoever speaks with its harness saw: an integration, or a domain above that reads what a program without a terminal
/// prints. `began`: when a hook that saw it was started. **What comes back the agent is to be told now,** for its conversation
/// begins or goes on, or was compacted.
///
/// All of it is one unit: first everything that was seen, then what follows from it. So nobody is told of the end of a turn in
/// whose last report three tasks end, too, before those are there.
pub fn saw(cx: &mut Cx<'_>, agent: AgentId, facts: Vec<Fact>, began: Option<Serial>) -> Option<Text> {
    let mut begins = false;
    for fact in &facts {
        begins |= sees(cx, agent, fact, began.map(|began| began.get()));
    }
    let reports = facts.iter().cloned().map(|fact| Report::Saw { fact: as_it_is_kept(fact), began });
    agents::hears(cx, agent, reports);
    facts.into_iter().for_each(|fact| cx.tell(News::Saw { agent, fact }));
    if begins { put_together(cx.model, agent, TOLD_AT_START) } else { None }
}
/// What `Activity` doesn't keep. Whether its conversation begins, goes on or was compacted, so that it has to be told its context.
fn sees(cx: &mut Cx<'_>, agent: AgentId, fact: &Fact, began: Option<u64>) -> bool {
    let now = cx.now();
    match fact {
        Fact::Now(_) => agents::is_linked(cx, agent),
        Fact::Conversation(it) => {
            agents::talks(cx, agent, it, began.unwrap_or(now.mono.0).min(now.mono.0));
            return it.resumed.is_some();
        }
        Fact::Compacted(_) => return true,
        Fact::Model(it) => cx.model.activity.change_doing(agent, |doing| doing.thinking = it.thinking.clone()),
        Fact::Context(it) => {
            let context = ContextUse { used: it.used, window: it.window, estimated: false, at: now.wall };
            cx.model.activity.change_doing(agent, |doing| doing.context = Some(context));
        }
        _ => {}
    }
    false
}

/// So much of what a task gave is kept. It is in memory for each of an agent's last tasks.
const TASK_RESULT_CHARS_MAX: usize = 64 << 10;
fn as_it_is_kept(mut fact: Fact) -> Fact {
    if let Fact::TaskEnded(end) = &mut fact {
        end.output = end.output.take().and_then(|output| last_lines(output.as_str()));
        end.result = end.result.take().map(|result| agents::shortened(&result, TASK_RESULT_CHARS_MAX, "Deckhand keeps no more of what a task gave"));
    }
    fact
}

/// The last ten lines that say something, of the last 64 KiB of what a command printed. The line in which those begin isn't
/// whole, so it isn't one of them. Nothing of a private key is, also if only its end is there.
pub(super) fn last_lines(output: &str) -> Option<Text> {
    const LINES: usize = 10;
    const BYTES: usize = 64 << 10;
    let from = output.ceil_char_boundary(output.len().saturating_sub(BYTES));
    let window = if from == 0 { output } else { output[from..].split_once('\n').map_or("", |(_, rest)| rest) };
    let window = without_escapes(window);
    let (mut lines, mut in_key): (Vec<&str>, bool) = (vec![], false);
    for line in window.lines() {
        let line = line.rsplit('\r').find(|part| !part.trim().is_empty()).unwrap_or_default().trim_end();
        let marks = |what: &str| line.contains(what) && line.contains("PRIVATE KEY-----");
        if marks("-----END ") {
            if !in_key {
                // (it began before all of this)
                lines.clear();
            }
            in_key = false;
            lines.push("[a private key]");
        } else if marks("-----BEGIN ") {
            in_key = true;
        } else if !in_key && !line.trim().is_empty() {
            lines.push(line);
        }
    }
    if in_key {
        lines.push("[a private key]");
    }
    let last = lines[lines.len().saturating_sub(LINES)..].join("\n");
    (!last.is_empty()).then(|| Text::new(last).expect("it is shorter than what it is from"))
}
/// Without what only a terminal understands: colours, titles, links.
fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => drop(chars.find(|c| ('@'..='~').contains(c))),
                // (a title or a link ends with a bell or with ESC \)
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    while let Some(c) = chars.next().filter(|c| *c != '\u{7}') {
                        if c == '\u{1b}' {
                            chars.next_if_eq(&'\\');
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\n' | '\r' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

// ---- what it is told at its start

/// Whoever stands above `activity` and has something to tell an agent when its conversation begins or goes on, and after each
/// compaction. `tables::TOLD_AT_START` names them, in the order in which it is said.
pub trait AtItsStart: Sync {
    /// Empty if there is nothing, or if no whole piece of it fits. `room`: so many UTF-16 units, since harnesses count in those.
    fn told(&self, model: &Model, agent: AgentId, room: usize) -> String;
}
/// So much is told at once, in UTF-16 units. Claude Code takes 10,000 from a hook, and the comments and news that come along with
/// it need some of that.
const CONTEXT_MAX: usize = 8_000;

/// **All that an agent is told at its start is put together here, and nowhere else.** In this order, and each gets the room that
/// those before it have left:
///
/// 1. What the user approves of in its project. That is short (`policy` takes 20, of one sentence each) and always whole.
/// 2. What the domains above have, in the order of `TOLD_AT_START`. What doesn't fit any more they leave out themselves, in whole pieces. Who
///    says more than there is room for isn't heard.
pub(super) fn put_together(model: &Model, agent: AgentId, above: &[&dyn AtItsStart]) -> Option<Text> {
    let units = |text: &str| text.encode_utf16().count();
    let mut all = approvals(model, agent);
    for it in above {
        let room = CONTEXT_MAX.saturating_sub(units(&all) + 2);
        let told = it.told(model, agent, room);
        if !told.is_empty() && units(&told) <= room {
            all += if all.is_empty() { "" } else { "\n\n" };
            all += &told;
        }
    }
    (!all.is_empty()).then(|| Text::new(all).expect("it is short"))
}
fn approvals(model: &Model, agent: AgentId) -> String {
    let role = policy::rights_of(model, &agent).map(|rights| rights.role);
    let Some((project, role)) = agents::project_of(model, agent).zip(role) else { return String::new() };
    let each: Vec<_> = policy::standing(model, &project, role).map(|it| format!("- {}", it.text.as_str())).collect();
    if each.is_empty() { String::new() } else { format!("The user approves of this in every session of this project. It is no permission: what is refused stays refused.\n{}", each.join("\n")) }
}

/// With its flags a harness starts other programs and asks less, which would undo a shell that is switched off. So only the user
/// and their scripts give any.
pub fn flags_are_the_users(start: &AgentStart, who: &Caller) -> Result<(), Refusal> {
    let gives_any = start.flags.as_ref().is_some_and(|flags| !flags.is_empty());
    if gives_any && !who.is_user() && *who != (Caller::Script {}) {
        return Err(Refusal::new(ErrorCode::UserOnly, "Only the user gives a harness flags of its own. Start it without `flags`."));
    }
    Ok(())
}
