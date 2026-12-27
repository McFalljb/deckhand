//! A launch and a snapshot can name one job differently. Bind only a one-to-one match, before Activity looks for omissions.

use deckhand_protocol::{
    activity::{Activity, Seen},
    agent::{Fact, TaskBeganFact, TaskKind},
    text::Line,
};

pub(super) fn prepare(current: &mut Activity, seen: &mut Seen) {
    let another = seen.conversation.as_ref().is_some_and(|it| it.resumed.is_some() || current.conversation().is_some_and(|was| *was != it.conversation));
    for fact in &mut seen.facts {
        match fact {
            Fact::TaskBegan(task) => label(task),
            Fact::Tasks(list) => {
                // Claude's Stop and SubagentStop both list background work, not the native agents in front of the turn.
                list.background = Some(true);
                if !another {
                    join(current, &mut list.running);
                }
                list.running.iter_mut().for_each(label);
            }
            Fact::Now(now) => now.running.iter_mut().for_each(label),
            _ => {}
        }
    }
}

/// The title goes to other agents and the bell. A timer's prompt, too, is a command, not a description.
fn label(task: &mut TaskBeganFact) {
    let title = task.title.as_str().trim();
    let has_command = task.command.as_ref().is_some_and(|text| !text.as_str().is_empty() && title.contains(text.as_str()));
    if task.kind == TaskKind::Timer || title.is_empty() || has_command {
        let kind = match task.kind {
            TaskKind::Command => "shell",
            TaskKind::Watch => "monitor",
            TaskKind::Timer => "wakeup",
            TaskKind::Detached => "server",
            TaskKind::Subagent => "subagent",
        };
        task.title = Line::cleaned(&format!("{kind} #{}", task.task));
    }
}

fn matches(launch: &Line, listed: &Line) -> bool {
    let (a, b) = (launch.as_str(), listed.as_str());
    a.len().min(b.len()) >= 4 && (a.starts_with(b) || a.ends_with(b) || b.starts_with(a) || b.ends_with(a))
}
fn join(current: &mut Activity, running: &mut Vec<TaskBeganFact>) {
    let open = || current.named_tasks().filter(|(_, _, row)| row.ended.is_none());
    // A native agent can also appear in a background snapshot. Only its own end may finish it.
    running.retain(|it| it.kind != TaskKind::Subagent || !open().any(|(id, alias, row)| row.kind == TaskKind::Subagent && id == &it.task && alias.is_none()));
    let listed: Vec<_> = running.iter().filter(|task| task.kind == TaskKind::Command).map(|task| task.task.clone()).collect();
    let mut joins = vec![];
    for (id, alias, row) in open().filter(|(_, _, row)| row.kind == TaskKind::Command) {
        if listed.contains(id) {
            continue;
        }
        if let Some(alias) = alias {
            if alias != id && listed.contains(alias) && current.task(alias).is_none() {
                joins.push((id.clone(), alias.clone()));
            }
            continue;
        }
        let mut names = listed.iter().filter(|name| matches(id, name) && current.task(name).is_none());
        let Some(name) = names.next() else { continue };
        if names.next().is_some() || open().any(|(other, bound, it)| it.kind == row.kind && other != id && bound.map_or_else(|| matches(other, name), |alias| alias == name)) {
            continue;
        }
        joins.push((id.clone(), name.clone()));
    }
    for (launch, alias) in joins {
        current.listed_as(&launch, &alias);
        for task in running.iter_mut().filter(|task| task.task == alias) {
            task.task = launch.clone();
        }
    }
}
