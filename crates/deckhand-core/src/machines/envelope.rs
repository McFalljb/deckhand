//! The sender's identity is part of the message kind. Never fall back to a user's command.
use super::{IN_FLIGHT_MAX, Machines, pass_on::Forward};
use crate::{
    engine::Cx,
    model::Model,
    plugins,
    policy::{self, Origin, StartedBy},
};
use deckhand_protocol::{
    agent::Confinement,
    caller::Caller,
    command::{Command, desk::NewProject},
    error::{ErrorCode, Refusal},
    id::{AgentId, MachineId, is_on_another_machine},
    message::{AgentRequest, ClientMessage, PluginRequest, Request, Visitor},
    policy::AgentRights,
};

fn denied() -> Refusal {
    Refusal::new(ErrorCode::UserOnly, "The caller is not allowed to send this command to another machine.")
}
fn home(from: &Caller) -> Result<MachineId, Refusal> {
    match from {
        Caller::UserElsewhere { machine } => Ok(*machine),
        _ => Err(denied()),
    }
}

// Send only the effective ceiling. A peer needs neither home project ids nor home settings.
fn rights(model: &Model, agent: &AgentId) -> Option<AgentRights> {
    policy::rights_of(model, agent).map(|it| AgentRights { role: it.role, opens_tabs: it.opens_tabs, bounds: it.all(), set: vec![] })
}

pub(super) fn updates(model: &Model, machine: MachineId) -> Vec<ClientMessage> {
    model[Machines].visited.iter().filter(|((peer, _), _)| *peer == machine).map(|((_, agent), _)| ClientMessage::Visitor(Visitor { agent: *agent, rights: rights(model, agent) })).collect()
}

/// Keep withdrawals through queue coalescing, until the batch leaves.
pub(super) fn prune(cx: &mut Cx<'_>, machine: MachineId, messages: &[ClientMessage]) {
    for msg in messages {
        if let ClientMessage::Visitor(it) = msg
            && it.rights.is_none()
        {
            cx.model[Machines].visited.remove(&(machine, it.agent));
        }
    }
}

/// A withdrawal may have been lost on the previous link. Only the fresh snapshot restores a grant.
pub(super) fn withdraw(cx: &mut Cx<'_>, machine: MachineId) {
    for id in cx.model[Machines].visitors.remove_each(|id, _| id.machine == Some(machine)) {
        policy::visits(cx, &id, None);
    }
}

fn admit(cx: &mut Cx<'_>, agent: AgentId, rights: AgentRights) -> Result<(), Refusal> {
    let visitors = &mut cx.model[Machines].visitors;
    if visitors.get(&agent).is_none() {
        if visitors.iter().filter(|(id, _)| id.machine == agent.machine).count() >= IN_FLIGHT_MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, "Too many visiting agents."));
        }
        if policy::origin(cx.model, &agent).is_none() {
            policy::begins(cx, agent, Origin::new(StartedBy::Elsewhere(Default::default()), None, Confinement::None, false))?;
        }
        cx.model[Machines].visitors.insert(agent, ());
    }
    policy::visits(cx, &agent, rights);
    Ok(())
}

pub(super) fn visitor(cx: &mut Cx<'_>, from: &Caller, it: Visitor) -> Result<(), Refusal> {
    let machine = home(from)?;
    if it.agent.machine.is_some() || it.rights.as_ref().is_some_and(|r| !r.set.is_empty()) {
        return Err(denied());
    }
    let agent = AgentId::on(machine, it.agent.local);
    // A refresh never creates an origin. Only a real command can do that.
    if let Some(rights) = it.rights {
        if policy::origin(cx.model, &agent).is_some() {
            admit(cx, agent, rights)?;
        }
    } else {
        cx.model[Machines].visitors.remove(&agent);
        policy::visits(cx, &agent, None);
    }
    Ok(())
}

pub fn agent_command(cx: &mut Cx<'_>, from: &Caller, it: &AgentRequest) -> Result<Caller, Refusal> {
    let machine = home(from)?;
    if it.agent.machine.is_some()
        || !it.rights.set.is_empty()
        || is_on_another_machine(it.command.clone())
        || matches!(&it.command, Command::ProjectAdd(add) if matches!(&add.what, NewProject::Folder(f) if f.machine.is_some()))
        || matches!(&it.command, Command::AgentStart(start) if start.flags.is_some())
    {
        return Err(denied());
    }
    let agent = AgentId::on(machine, it.agent.local);
    admit(cx, agent, it.rights.clone())?;
    Ok(Caller::Agent { agent, role: it.rights.role })
}

pub(super) fn plugin_command(model: &Model, from: &Caller, it: &PluginRequest) -> Result<Caller, Refusal> {
    home(from)?;
    let call = &it.call;
    if is_on_another_machine(call.clone()) || plugins::current(model, &call.plugin).is_none_or(|active| active.package != call.package) {
        return Err(denied());
    }
    Ok(Caller::Plugin { plugin: call.plugin.clone() })
}

pub(super) fn wrap(cx: &mut Cx<'_>, machine: MachineId, req: Request) -> Result<(ClientMessage, Option<plugins::Run>), Refusal> {
    let Request { id, command } = req;
    if let Command::PluginAction(call) = command {
        let run = match cx.caller {
            Caller::Plugin { plugin } if plugin == &call.plugin => Some(plugins::current(cx.model, plugin).filter(|run| run.package == call.package).ok_or_else(denied)?),
            Caller::UserHere {} | Caller::UserInBrowser { .. } => None,
            _ => return Err(denied()),
        };
        return Ok((ClientMessage::PluginCommand(PluginRequest { id, call }), run));
    }
    let msg = match cx.caller {
        Caller::UserHere {} | Caller::UserInBrowser { .. } => ClientMessage::Command(Request { id, command }),
        Caller::Agent { agent, role } if agent.machine.is_none() => {
            if matches!(&command, Command::AgentStart(start) if start.flags.is_some()) {
                return Err(Refusal::new(ErrorCode::UserOnly, "Only the user can supply launch flags."));
            }
            let rights = rights(cx.model, agent).filter(|r| r.role == *role).ok_or_else(denied)?;
            let visited = &mut cx.model[Machines].visited;
            if visited.get(&(machine, *agent)).is_none() {
                if visited.iter().filter(|((peer, _), _)| *peer == machine).count() >= IN_FLIGHT_MAX {
                    return Err(Refusal::new(ErrorCode::QueueFull, "Too many visiting agents."));
                }
                visited.insert((machine, *agent), ());
            }
            ClientMessage::AgentCommand(AgentRequest { id, agent: *agent, rights, command })
        }
        _ => return Err(denied()),
    };
    Ok((msg, None))
}

pub(super) fn valid(cx: &Cx<'_>, forward: &Forward, msg: &ClientMessage) -> bool {
    if !cx.still_authorized(forward.local, &forward.caller) {
        return false;
    }
    match (&forward.caller, msg) {
        (Caller::Agent { agent, .. }, ClientMessage::AgentCommand(it)) => agent == &it.agent && rights(cx.model, agent).as_ref() == Some(&it.rights),
        (Caller::Plugin { plugin }, ClientMessage::PluginCommand(it)) => {
            forward.run.as_ref().is_some_and(|run| plugins::current(cx.model, plugin).as_ref() == Some(run) && run.package == it.call.package)
        }
        (Caller::UserHere {} | Caller::UserInBrowser { .. }, ClientMessage::Command(_) | ClientMessage::PluginCommand(_)) => true,
        _ => false,
    }
}
