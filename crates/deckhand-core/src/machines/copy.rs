//! Only one piece of one local transcript leaves at a time. Each piece has a normal
//! request id and goes through the same view barrier and caller recheck as any other act.
use super::{
    ConnGen, Machines, dispatch_on_link, online,
    pass_on::{self, Forward},
    queue_send, window,
};
use crate::{
    engine::{Cx, GivenUp, Handle, LinkId, Outcome, Step, on},
    model::Model,
    sessions::{self, Contents, ReadPi, Viewer},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use deckhand_protocol::{
    command::{
        CommandName,
        desk::{ConversationReceiveCopy, ConversationReceiveCopyReply, ConversationResumeCopy, SessionReply},
    },
    error::{ErrorCode, Refusal},
    id::{MachineId, ProjectId, RequestId},
    json::Typed,
    number::Count,
    text::Line,
};
use std::time::Duration;
fn stale() -> Refusal {
    Refusal::new(ErrorCode::Stale, "Choose the project on the other machine again.")
}
#[derive(Debug, Clone, PartialEq)]
struct CopyTo {
    args: ConversationResumeCopy,
    generation: ConnGen,
    window: LinkId,
    source: ReadPi,
}
impl CopyTo {
    fn current(&self, model: &Model) -> Result<(), Refusal> {
        let a = &self.args;
        if model.engine.window() != Some(self.window) || online(model, a.to)? != self.generation || a.project.machine != Some(a.to) {
            return Err(stale());
        }
        let link = model[Machines].links.get(&a.to).ok_or_else(stale)?;
        let core = link.remote_core.as_ref().ok_or_else(stale)?;
        let row = link.views().and_then(|v| v.projects.as_ref()?.0.get(&a.project)).ok_or_else(stale)?;
        if !link.gate.has_full_on_current()
            || link.gate.wants_full()
            || row.project != a.project
            || row.missing
            || row.temporary
            || row.name.as_str().rsplit('/').next() != Some(self.source.folder.name())
            || a.folder.as_ref() != Some(&row.folder)
            || a.core.as_ref().is_none_or(|run| run.as_str() != core.epoch.get().to_string())
        {
            return Err(stale());
        }
        Ok(())
    }
    fn send(self, cx: &mut Cx<'_>, data: Contents, offset: usize) -> Outcome<SessionReply> {
        self.current(cx.model)?;
        if self.source != sessions::export(&cx.see(), &self.args.conversation)? {
            return Err(stale());
        }
        let end = data.0.len().min(offset + sessions::PART);
        let part = ConversationReceiveCopy {
            project: ProjectId::here(self.args.project.local),
            harness: "pi".parse().expect("pi"),
            conversation: Line::cleaned(self.args.conversation.local.as_str()),
            offset: Count::new(offset as u64).expect("bounded"),
            data: STANDARD.encode(&data.0[offset..end]),
            last: Some(end == data.0.len()),
        };
        let peer = self.args.to;
        let (id, msg) = dispatch_on_link(cx, peer, self.generation, part.into())?;
        let f = Forward {
            local: cx.request().expect("copy request"),
            caller: cx.caller.clone(),
            command: CommandName::ConversationReceiveCopy,
            target: deckhand_protocol::authority::Target::ITSELF,
            run: None,
            sent: false,
            viewer: Viewer::Window,
        };
        cx.model[Machines].forwards.insert((peer, id), f);
        queue_send(cx, peer, self.generation, vec![msg]);
        cx.is_noticed();
        cx.wait(on::word(Duration::from_secs(60)), Sending { to: self, id, data, end })
    }
}
impl Handle<Machines> for ConversationResumeCopy {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<SessionReply> {
        let window = window(cx)?;
        let generation = online(cx.model, self.to)?;
        if cx.waiting::<CopyTo>().next().is_some() || cx.waiting::<Sending>().next().is_some() {
            return Err(Refusal::new(ErrorCode::Busy, "Another copy is in progress."));
        }
        let source = sessions::export(&cx.see(), &self.conversation)?;
        let target = CopyTo { args: self, generation, window, source };
        target.current(cx.model)?;
        cx.wait(on::work(target.source.clone()), target)
    }
}
impl Step for CopyTo {
    type Came = Contents;
    type Reply = SessionReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<SessionReply> {
        self.send(cx, came?, 0)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Sending {
    to: CopyTo,
    id: RequestId,
    data: Contents,
    end: usize,
}
impl Step for Sending {
    type Came = Result<Typed, Refusal>;
    type Reply = SessionReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<SessionReply> {
        let reply = came.map_err(|_| pass_on::unknown())??.read::<ConversationReceiveCopyReply>().map_err(|_| stale())?;
        match (reply.session, self.end == self.data.0.len()) {
            (Some(session), true) if session.machine == Some(self.to.args.to) => Ok(SessionReply { session, tab: None }.into()),
            (None, false) => self.to.send(cx, self.data, self.end),
            _ => Err(Refusal::new(ErrorCode::BadMessage, "Unexpected answer to conversation copy.")),
        }
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        pass_on::forget(cx, (self.to.args.to, self.id));
    }
}
pub(super) fn leaving(cx: &Cx<'_>, machine: MachineId, id: RequestId) -> bool {
    cx.waiting::<Sending>().any(|s| s.to.args.to == machine && s.id == id && s.to.current(cx.model).is_ok())
}
pub(super) fn finish(cx: &mut Cx<'_>, key: (MachineId, RequestId), answer: Result<Typed, Refusal>) {
    cx.end(&answer, |s: &Sending| (s.to.args.to, s.id) == key);
}
