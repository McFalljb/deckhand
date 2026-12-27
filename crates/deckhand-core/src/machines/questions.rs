//! Only the answer to a command that we sent can put a remote question in the local bar.
use super::{ConnGen, Machines, current_gen, dispatch_on_link, pass_on, queue_send, record_of};
use crate::{
    engine::{Cx, Outcome, tokens_match},
    views::See,
};
use deckhand_protocol::{
    authority::{AcceptToken, Asker},
    caller::Caller,
    command::{
        Command, CommandName,
        desk::{ConfirmAccept, ConfirmCancel, Done},
    },
    error::{ErrorCode, Refusal},
    id::{AskId, MachineId, RequestId},
    message::NeedsConfirmation,
    table::Table,
    text::{Text, Wall},
    version::OrNew,
    view::{AskRow, Asked, AskedToConfirm},
};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Question {
    pub machine: MachineId,
    generation: ConnGen,
    pub request: RequestId,
    by: Caller,
    command: CommandName,
    at: Wall,
    remote: AskId,
    token: Option<AcceptToken>,
    local: Option<AcceptToken>,
    summary: Text,
}

pub(super) fn park(cx: &mut Cx<'_>, machine: MachineId, generation: ConnGen, request: RequestId, mut ask: NeedsConfirmation) {
    let Some(sent) = cx.model[Machines].forwards.get(&(machine, request)).cloned() else { return };
    if !sent.caller.is_user() || !ask.may_cancel || ask.ask.machine != Some(machine) {
        pass_on::finish(cx, machine, request, Err(Refusal::new(ErrorCode::UserOnly, "The user must do this from the window.")));
        return;
    }
    if cx.model[Machines].questions.iter().any(|(_, q)| q.machine == machine && (q.request == request || q.remote == ask.ask)) {
        return;
    }
    let Some(record) = record_of(cx.model, machine) else { return };
    let text = ask.summary.as_str();
    let summary = if text.contains(['/', '\\']) || text.len() > 300 || text.chars().any(char::is_control) { sent.command.about() } else { text };
    let summary = Text::new(format!("On {}: {summary}", record.name)).expect("bounded summary");
    let local = ask.token.as_ref().and_then(|_| AcceptToken::told_to(Asker::UserHere, sent.command, &sent.target, cx.random_secret()));
    let id = cx.new_id();
    let q = Question { machine, generation, request, by: sent.caller, command: sent.command, at: cx.now().wall, remote: ask.ask, token: ask.token.take(), local, summary };
    cx.model[Machines].questions.insert(id, q);
}

pub fn in_confirmations(see: &See<'_>, into: &mut Table<AskId, AskRow>) {
    if !matches!(see.who, Caller::UserHere {} | Caller::UserInBrowser { .. }) {
        return;
    }
    super::consent::show(see, into);
    for (&ask, q) in see.model[Machines].questions.iter() {
        let token = if matches!(see.who, Caller::UserHere {}) { q.local.clone() } else { None };
        let asked = Asked::Confirm(AskedToConfirm { command: OrNew::Known(q.command), summary: q.summary.clone(), may_cancel: true, token, detail: None });
        into.0.insert(ask, AskRow { ask, by: q.by.clone(), asked, at: q.at, until: None, project: None, session: None, tab: None });
    }
}

pub(super) fn answer(cx: &mut Cx<'_>, ask: AskId, yes: Option<AcceptToken>) -> Option<Outcome<Done>> {
    if matches!(cx.caller, Caller::UserHere {}) && cx.model[Machines].consent.get(&()).is_some_and(|q| q.ask == ask) {
        return Some(super::consent::answer(cx, ask, yes));
    }
    let q = cx.model[Machines].questions.get(&ask)?.clone();
    Some(reply(cx, ask, q, yes))
}
fn reply(cx: &mut Cx<'_>, ask: AskId, q: Question, yes: Option<AcceptToken>) -> Outcome<Done> {
    let denied = || Refusal::new(ErrorCode::UserOnly, "Only the user in this window can agree to this.");
    if current_gen(cx.model, q.machine) != Some(q.generation) || !cx.model[Machines].forwards.get(&(q.machine, q.request)).is_some_and(|f| f.caller == q.by) {
        return Err(denied());
    }
    let remote = AskId::here(q.remote.local);
    let command: Command = match (cx.caller, yes) {
        (Caller::UserHere {}, Some(word)) if q.local.as_ref().is_some_and(|t| tokens_match(t.reveal(), word.reveal())) => ConfirmAccept { ask: remote, token: q.token.ok_or_else(denied)? }.into(),
        (Caller::UserHere {} | Caller::UserInBrowser { .. }, None) => ConfirmCancel { ask: remote }.into(),
        _ => return Err(denied()),
    };
    let (_, message) = dispatch_on_link(cx, q.machine, q.generation, command)?;
    queue_send(cx, q.machine, q.generation, vec![message]);
    cx.model[Machines].questions.remove(&ask);
    Ok(Done {}.into())
}
