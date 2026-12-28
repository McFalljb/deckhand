//! Join a local engine wait to one peer request. Resume, not resending, settles an interrupted act.
use super::{
    ConnGen, LinkEffects, Machines, current_gen, dispatch_on_link, envelope,
    mirror::{self, Selection},
    questions, queue_send, sync_journal,
};
use crate::{
    engine::{
        self, Cx, GivenUp, Outcome, Step,
        command::{Remote, remote},
        on,
    },
    model::Model,
    plugins,
    sessions::{self, Viewer},
};
use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        Command, CommandName,
        desk::{CountReply, Done, NewProject, ProjectReply, RequestOutcomeReply, SessionMarkAllRead},
    },
    error::{ErrorCode, Refusal},
    id::{MachineId, RequestId, addressed_to},
    json::Typed,
    message::{ClientMessage, Final},
    policy::Reach,
    text::Line,
    view::MachineState,
};
use std::{collections::BTreeMap, time::Duration};

type Key = (MachineId, RequestId);
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Forward {
    pub local: RequestId,
    pub caller: Caller,
    pub command: CommandName,
    pub target: Target,
    pub run: Option<plugins::Run>,
    pub sent: bool,
    pub(super) viewer: Viewer,
}
#[derive(Debug, Clone, PartialEq)]
struct Waiting(Key);
impl Step for Waiting {
    type Came = Result<Typed, Refusal>;
    type Reply = Typed;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Typed> {
        Ok(came.map_err(|_| unknown())??.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        forget(cx, self.0);
    }
}
pub(super) fn unknown() -> Refusal {
    Refusal::new(ErrorCode::Interrupted, "The machine may have acted. Check its state before trying again.")
}
fn offline() -> Refusal {
    Refusal::new(ErrorCode::MachineOffline, "That machine is offline.")
}
pub(super) fn forget(cx: &mut Cx<'_>, key: Key) -> Option<Forward> {
    cx.model[Machines].questions.remove_each(|_, q| (q.machine, q.request) == key);
    cx.model[Machines].forwards.remove(&key)
}

pub(super) fn warning(model: &Model, machine: MachineId, command: &Command) -> Option<engine::Warning> {
    if !matches!(command, Command::PluginApprove(_) | Command::ServiceSave(_) | Command::ServiceLogs(_)) {
        return None;
    }
    let record = super::record_of(model, machine)?;
    Some(engine::Warning::new(&(machine, &record.name, command), format!("On {}.", record.name)))
}

pub fn about(_: &Model, _: MachineId, command: &Command) -> Target {
    let is = match command {
        Command::AgentStart(start) => Is::NewAgent { beside: !matches!(start.place, deckhand_protocol::command::agents::AgentPlace::Child(_)), started: false, other_account: false },
        Command::ProjectAdd(_) | Command::ProjectSelect(_) | Command::SessionFocus(_) => Is::Thing { started: false, taken_over: false },
        _ => engine::command::unknown(command.name()),
    };
    Target::new(Reach::PairedMachines, is)
}

pub fn pass_on(cx: &mut Cx<'_>, machine: MachineId, command: &Command) -> Outcome<Typed> {
    #[cfg(any(test, feature = "sim"))]
    if crate::probe::stands_in(cx.model) && super::record_of(cx.model, machine).is_none() {
        return engine::stand_in::does(cx, None);
    }
    let viewer = Viewer::of(&cx.see());
    if matches!(cx.caller, Caller::UserElsewhere { .. }) || matches!(cx.caller,Caller::Agent {agent,..} if agent.machine.is_some()) {
        return Err(Refusal::new(ErrorCode::MixedMachines, "This command cannot go through a second machine."));
    }
    match remote(command.name()) {
        Remote::Here => {
            let what = match command {
                Command::ProjectSelect(it) => Selection::Project(it.project),
                Command::SessionFocus(it) => Selection::Session(it.session),
                _ => return Err(Refusal::new(ErrorCode::Unsupported, "This command belongs to the local window.")),
            };
            mirror::choose(cx, viewer, what)?;
            return Ok(Typed::of(&Done {}).into());
        }
        Remote::Refuse => return Err(Refusal::new(ErrorCode::UserOnly, "Do this on the machine itself.")),
        Remote::Pass => {}
    }
    let generation = current_gen(cx.model, machine).ok_or_else(offline)?;
    let mut there = command.clone();
    addressed_to(machine, &mut there).map_err(|_| Refusal::new(ErrorCode::MixedMachines, "Name only one machine."))?;
    if let Command::ProjectAdd(add) = &mut there
        && let NewProject::Folder(folder) = &mut add.what
    {
        folder.machine = None;
    }
    let (id, msg) = dispatch_on_link(cx, machine, generation, there)?;
    let ClientMessage::Command(req) = msg else { unreachable!() };
    let (msg, run) = envelope::wrap(cx, machine, req)?;
    let forward =
        Forward { local: cx.request().expect("a forwarded request"), caller: cx.caller.clone(), command: command.name(), target: about(cx.model, machine, command), run, sent: false, viewer };
    cx.model[Machines].forwards.insert((machine, id), forward);
    queue_send(cx, machine, generation, vec![msg]);
    cx.is_noticed();
    cx.wait(on::word(Duration::from_secs(3600)), Waiting((machine, id)))
}

/// Called only when the transport takes a committed batch. Recheck both the caller and its current grant.
pub(super) fn leaving(cx: &mut Cx<'_>, machine: MachineId, msg: &ClientMessage) -> bool {
    let id = match msg {
        ClientMessage::AgentCommand(it) => it.id,
        ClientMessage::PluginCommand(it) => it.id,
        ClientMessage::Command(it) => it.id,
        _ => return true,
    };
    let Some(f) = cx.model[Machines].forwards.get(&(machine, id)) else {
        if matches!(msg,ClientMessage::Command(it) if matches!(it.command,Command::RequestOutcome(_) | Command::ConfirmAccept(_) | Command::ConfirmCancel(_))) {
            return true;
        }
        if cx.model[Machines].fans.iter().any(|(_, fan)| fan.waiting.contains_key(&(machine, id))) {
            return true;
        }
        if let Some(link) = cx.model[Machines].links.change(&machine) {
            link.resume.unsent(id);
        }
        sync_journal(cx, machine);
        return false;
    };
    if !envelope::valid(cx, f, msg) || f.command == CommandName::ConversationReceiveCopy && !super::copy::leaving(cx, machine, id) {
        if let Some(link) = cx.model[Machines].links.change(&machine) {
            link.resume.unsent(id);
        }
        sync_journal(cx, machine);
        finish(cx, machine, id, Err(Refusal::new(ErrorCode::UserOnly, "The caller's permission changed while waiting.")));
        return false;
    }
    cx.model[Machines].forwards.change(&(machine, id)).expect("checked").sent = true;
    true
}

pub(super) fn delivered(cx: &mut Cx<'_>, machine: MachineId, generation: ConnGen, eff: &LinkEffects) {
    for (id, ask) in &eff.confirmations {
        if cx.model[Machines].forwards.get(&(machine, *id)).is_some_and(|f| f.sent) {
            questions::park(cx, machine, generation, *id, ask.clone());
        }
    }
    for result in &eff.released {
        let answer = match &result.answer {
            Final::Ok(ok) => Ok(ok.reply.clone()),
            Final::Refused(no) => Err(no.refusal.only_code().in_words("The other machine refused this command.")),
        };
        finish(cx, machine, result.id, answer);
    }
    for (id, outcome) in &eff.reconciled {
        if !matches!(outcome, RequestOutcomeReply::Running(_)) {
            finish(cx, machine, *id, Err(unknown()));
        }
    }
}

pub(super) fn finish(cx: &mut Cx<'_>, machine: MachineId, id: RequestId, answer: Result<Typed, Refusal>) {
    let key = (machine, id);
    if let Some(f) = forget(cx, key) {
        if f.command == CommandName::ConversationReceiveCopy {
            super::copy::finish(cx, key, answer);
            return;
        }
        if f.command == CommandName::ProjectAdd
            && f.caller.is_user()
            && let Ok(reply) = &answer
            && let Ok(project) = reply.read::<ProjectReply>()
        {
            let _ = mirror::choose(cx, f.viewer, Selection::Project(project.project));
        }
        cx.end(&answer, |step: &Waiting| step.0 == key);
        return;
    }
    let Some(local) = cx.model[Machines].fans.iter().find_map(|(local, fan)| fan.waiting.contains_key(&key).then_some(*local)) else { return };
    let fan = cx.model[Machines].fans.change(&local).expect("found");
    let name = fan.waiting.remove(&key).expect("outstanding");
    if let Some(reply) = answer.ok().and_then(|r| r.read::<CountReply>().ok()) {
        fan.count += reply.count.get().min(1 << 20);
    } else {
        fan.failed.push(name);
    }
    if fan.waiting.is_empty() {
        let fan = cx.model[Machines].fans.remove(&local).expect("finished");
        cx.answers(&Ok(fan.reply()), |step: &Marking| step.0 == local);
    }
}

pub(super) fn cut(cx: &mut Cx<'_>, machine: MachineId, removed: bool) {
    let questions: Vec<_> = cx.model[Machines].questions.iter().filter(|(_, q)| q.machine == machine).map(|(_, q)| q.request).collect();
    let keys: Vec<_> = cx.model[Machines].forwards.iter().filter(|((peer, id), f)| *peer == machine && (removed || !f.sent || questions.contains(id))).map(|(k, _)| *k).collect();
    for (_, id) in keys {
        finish(cx, machine, id, Err(unknown()));
    }
    let keys: Vec<_> = cx.model[Machines].fans.iter().flat_map(|(_, fan)| fan.waiting.keys().copied()).filter(|(peer, _)| *peer == machine).collect();
    for (_, id) in keys {
        finish(cx, machine, id, Err(unknown()));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Fan {
    count: u64,
    waiting: BTreeMap<Key, Line>,
    failed: Vec<Line>,
}
impl Fan {
    fn reply(mut self) -> CountReply {
        self.failed.extend(self.waiting.into_values());
        CountReply { count: deckhand_protocol::number::Count::new(self.count).expect("bounded counts"), failures: (!self.failed.is_empty()).then_some(self.failed) }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Marking(RequestId);
impl Step for Marking {
    type Came = ();
    type Reply = CountReply;
    fn go_on(self, cx: &mut Cx<'_>, _: Result<(), Refusal>) -> Outcome<CountReply> {
        Ok(cx.model[Machines].fans.remove(&self.0).ok_or_else(unknown)?.reply().into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        cx.model[Machines].fans.remove(&self.0);
    }
}

pub(super) fn mark_all(cx: &mut Cx<'_>) -> Outcome<CountReply> {
    let mut fan = Fan { count: sessions::sees_all(cx).into(), waiting: BTreeMap::new(), failed: vec![] };
    if matches!(cx.caller, Caller::UserHere {}) {
        let online: Vec<_> = cx.model[Machines]
            .links
            .iter()
            .filter(|(_, link)| link.state == MachineState::Online)
            .filter_map(|(id, link)| Some((*id, link.current_gen()?, cx.model[Machines].records.get(id)?.name.clone())))
            .collect();
        for (machine, generation, name) in online {
            match dispatch_on_link(cx, machine, generation, SessionMarkAllRead {}.into()) {
                Ok((id, msg)) => {
                    fan.waiting.insert((machine, id), name);
                    queue_send(cx, machine, generation, vec![msg]);
                }
                Err(_) => fan.failed.push(name),
            }
        }
    }
    if fan.waiting.is_empty() {
        return Ok(fan.reply().into());
    }
    let id = cx.request().expect("mark all request");
    cx.model[Machines].fans.insert(id, fan);
    cx.wait(on::word(Duration::from_secs(30)), Marking(id))
}
