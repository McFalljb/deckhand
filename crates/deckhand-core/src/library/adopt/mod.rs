//! Admit the whole selection before the first write. Each independent change has its own undo and a receipt in the ledger's commit.
mod backup;
mod plan;
use super::{
    Folders, Library,
    head::{self, Field, Head, Of, Value},
    list, profile,
    scope::Scope,
    skill::{self, Trusted, VerifiedAssets},
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Id, Item, Kind, Last, New, NewFile, NewFolder, Thing},
        },
        on,
    },
    ledger::{self, Change, Image, Part},
    model::{
        Model,
        place::{Place, Way, Words},
    },
    workspace,
};
pub(super) use backup::{Backup, Receipt, check, hear};
use deckhand_protocol::{
    activity::NonEmpty,
    authority::{Is, Target},
    command::{
        Command,
        desk::Done,
        library::{AdoptReply, AdoptRow, AgentProfileAdopt, LedgerKind, ProfileScope, SkillAdopt, ToolScope},
    },
    error::{ErrorCode, Refusal},
    id::{AdoptionId, ChangeId, ProposalId, SkillId},
    policy::Reach,
    text::{Line, Sha256},
    which::{FromSource, OrAll},
};
use plan::{Inspect, Plan};
use std::{collections::VecDeque, sync::Arc, time::Duration};

fn bad(reason: &str) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, reason)
}
fn stale() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The files or their folders changed. Preview the selection again.")
}
fn busy() -> Refusal {
    Refusal::new(ErrorCode::Busy, "A change here isn't over yet.")
}
fn too_large() -> Refusal {
    Refusal::new(ErrorCode::TooLarge, "Too much for one review. Select fewer items.")
}
fn direct(files: &mut dyn Files, at: &Place) -> Result<Option<Thing>, Refusal> {
    let found = files.at(at, Last::Itself)?;
    if found.real != *at || found.is.as_ref().is_some_and(|it| it.kind == Kind::Link) {
        return Err(Refusal::new(ErrorCode::NoAccess, "Deckhand never adopts through a link."));
    }
    Ok(found.is)
}
fn grant(cx: &Cx<'_>, item: Option<ledger::Item>) -> Target {
    Target::new(Reach::OwnSession, Is::LibraryItem { granted: item.is_some_and(|it| ledger::covers(cx, &it)) })
}
fn propose(cx: &mut Cx<'_>, command: Command, scope: OrAll<ToolScope>, target: Option<Words>) -> Result<ProposalId, Refusal> {
    let summary = Words::new(command.name().about());
    ledger::propose(
        cx,
        ledger::Proposed {
            kind: Line::cleaned("adoption"),
            summary,
            why: None,
            preview: None,
            target,
            scope,
            command,
            signature: None,
            similar_to: None,
            room: None,
            locked: false,
            conversation: None,
            plugin: None,
        },
    )
}
#[derive(Debug, Clone, PartialEq)]
enum Request {
    Skill(SkillAdopt),
    Profile(AgentProfileAdopt),
}
impl Request {
    fn which(&self) -> &OrAll<FromSource> {
        match self {
            Self::Skill(c) => &c.which,
            Self::Profile(c) => &c.which,
        }
    }
    fn skills(&self) -> bool {
        matches!(self, Self::Skill(_))
    }
    fn archive(&self) -> bool {
        (match self {
            Self::Skill(c) => c.archive_source,
            Self::Profile(c) => c.archive_source,
        }) == Some(true)
    }
    fn name(&self) -> Option<&str> {
        match self {
            Self::Skill(c) => c.name.as_ref().map(|n| n.local.as_str()),
            Self::Profile(c) => c.role.as_ref().map(Line::as_str),
        }
    }
    fn digest(&self) -> Option<Sha256> {
        match self {
            Self::Skill(c) => c.digest,
            Self::Profile(c) => c.digest,
        }
    }
    fn item(&self, name: &str) -> Result<ledger::Item, Refusal> {
        match self {
            Self::Skill(_) => Ok(skill::skill_item(&name.parse().map_err(|_| bad("Invalid skill name."))?)),
            Self::Profile(c) => profile::item(&Line::cleaned(name), &c.scope),
        }
    }
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let Some(at) = self.source(cx)? else { return Ok(grant(cx, None)) };
        let name = self.name().unwrap_or_else(|| plan::name(at.name(), self.skills()));
        Ok(grant(cx, head::is_name(name).then(|| self.item(name)).transpose()?))
    }
    fn source(&self, cx: &Cx<'_>) -> Result<Option<Place>, Refusal> {
        match self.which() {
            OrAll::This(one) => cx.place(&one.source, None).map(Some),
            OrAll::All(_) => Ok(None),
        }
    }
    fn inspect(self, cx: &mut Cx<'_>, proposal: bool) -> Outcome<AdoptReply> {
        let inspect = Inspect::new(cx, self)?;
        cx.wait(on::work(inspect.clone()), Checked { inspect, proposal })
    }
    fn proposal(self, cx: &mut Cx<'_>, digest: Sha256) -> Result<ProposalId, Refusal> {
        let target = self.source(cx)?.map(|at| Words::new(at.name()));
        let (command, scope) = match self {
            Self::Skill(c) => {
                let scope = c.scope.clone();
                (SkillAdopt { digest: Some(digest), ..c }.into(), scope)
            }
            Self::Profile(c) => {
                let scope = match &c.scope {
                    ProfileScope::Everywhere(_) => OrAll::ALL,
                    ProfileScope::Project(p) => OrAll::This(ToolScope { projects: NonEmpty::new(vec![p.project]), folders: None, harnesses: None, models: None }),
                };
                (AgentProfileAdopt { digest: Some(digest), ..c }.into(), scope)
            }
        };
        propose(cx, command, scope, target)
    }
}
macro_rules! handles {
    ($cmd:ident,$kind:ident) => {
        impl Handle<Library> for $cmd {
            fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
                Request::$kind(self.clone()).about(cx)
            }
            fn run(self, cx: &mut Cx<'_>) -> Outcome<AdoptReply> {
                Request::$kind(self).inspect(cx, false)
            }
            fn propose(self, cx: &mut Cx<'_>) -> Outcome<AdoptReply> {
                Request::$kind(self).inspect(cx, true)
            }
        }
    };
}
handles!(SkillAdopt, Skill);
handles!(AgentProfileAdopt, Profile);

#[derive(Debug, Clone, PartialEq)]
struct Checked {
    inspect: Inspect,
    proposal: bool,
}
impl Step for Checked {
    type Came = Plan;
    type Reply = AdoptReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Plan, Refusal>) -> Outcome<AdoptReply> {
        let Plan { mut reply, ready } = came?;
        let request = &self.inspect.request;
        if Inspect::new(cx, request.clone())? != self.inspect {
            return Err(stale());
        }
        if ready.iter().any(|it| it.places().any(|at| ledger::is_open(cx.model, at))) {
            return Err(busy());
        }
        let Some(digest) = request.digest() else { return Ok(reply.into()) };
        if digest != reply.digest {
            return Err(stale());
        }
        if reply.items.iter().any(|it| it.failed.is_some()) {
            return Err(Refusal::new(ErrorCode::Conflict, "Some selected files cannot be adopted. Resolve the conflicts first."));
        }
        if self.proposal {
            reply.proposal = Some(request.clone().proposal(cx, digest)?);
            return Ok(reply.into());
        }
        let batch = ready.len() > 1;
        Installing { inspect: self.inspect, reply, ready, batch }.next(cx)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Installing {
    inspect: Inspect,
    reply: AdoptReply,
    ready: VecDeque<plan::Ready>,
    batch: bool,
}
impl Installing {
    fn next(mut self, cx: &mut Cx<'_>) -> Outcome<AdoptReply> {
        let Some(next) = self.ready.front() else {
            self.reply.done = true;
            return Ok(self.reply.into());
        };
        let mut start = || {
            let request = &self.inspect.request;
            if Inspect::new(cx, request.clone())? != self.inspect {
                return Err(stale());
            }
            if next.places().any(|at| ledger::is_open(cx.model, at)) {
                return Err(busy());
            }
            let row = &mut self.reply.items[next.index];
            let item = request.item(row.name.as_str())?;
            let (change, receipt) = next.install(cx, row, request, item.clone(), self.batch, self.reply.change)?;
            let on = ledger::change_item(cx, &item, change)?;
            backup::remember(cx, receipt);
            Ok(on)
        };
        match start() {
            Ok(on) => cx.wait(on, self),
            Err(why) => self.stopped(why),
        }
    }
    fn stopped(mut self, why: Refusal) -> Outcome<AdoptReply> {
        if self.reply.change.is_none() {
            return Err(why);
        }
        let failed = self.ready.pop_front().unwrap();
        let row = &mut self.reply.items[failed.index];
        row.failed = Some(Line::cleaned(why.message()));
        row.backup = None;
        for it in self.ready {
            self.reply.items[it.index].skipped = Some(Line::cleaned("Stopped at an earlier failure."));
        }
        Ok(self.reply.into())
    }
}
impl Step for Installing {
    type Came = ChangeId;
    type Reply = AdoptReply;
    fn go_on(mut self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<AdoptReply> {
        let change = match came {
            Ok(id) => id,
            Err(why) => return self.stopped(why),
        };
        self.reply.change.get_or_insert(change);
        let row = &mut self.reply.items[self.ready.pop_front().unwrap().index];
        row.archived = row.backup.is_some();
        self.next(cx)
    }
}
