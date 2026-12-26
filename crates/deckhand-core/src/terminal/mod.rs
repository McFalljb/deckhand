//! Terminal emulators and the core's side of the holder's children.

mod look;
mod marks;
mod vt;

use deckhand_holder_wire::{
    ChildKey, Instance,
    attach::Attached,
    message::{Code, ToCore, ToHolder},
    record::{ChildRecord, Process, Step},
};
use deckhand_protocol::{
    activity::Exit,
    caller::Caller,
    message::{Facts, Panes, TerminalAttach, TerminalDetach},
    settings::SettingName,
};

use crate::{
    engine::{
        Cx, LinkId,
        command::stubs,
        io::{Effect, ProcessId},
    },
    model::{self, Domain, rows::state},
    settings,
};

state! {
    pub struct Terminals {
        /// The holder that there is a link to.
        holder: Live<(), Instance>,
        children: Live<ChildKey, Child>,
    }
}
#[derive(Debug, Clone)]
pub enum News {
    /// There is a link to this holder, and these are all the children that it has.
    Attached { holder: Instance, children: Vec<(ChildKey, Fate)> },
    /// The link is gone. The children may live on.
    HolderGone,
    /// It can be told something large again.
    HolderHasRoom,
    /// How the start of a child stands.
    Started { child: ChildKey, fate: Fate },
    /// The holder doesn't do something that it was asked for this child.
    Refused { child: ChildKey, code: Code },
    /// Its program has ended, and so has its output. Without an `exit` nobody knows how.
    Exited { child: ChildKey, exit: Option<Exit> },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// Nobody knows yet whether it runs.
    Starting,
    /// It runs, or did.
    Ran(ProcessId),
    /// It is certain that it never ran. `errno`: the system's reason.
    Failed { step: Step, errno: i32 },
}
impl Domain for Terminals {
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        let model::News::Settings(settings::News::Set(SettingName::KeepSessions)) = news else { return };
        if cx.model.terminal.holder().is_some() {
            says_whether_to_keep(cx);
        }
    }
}
/// Says that it is `terminal` that speaks to the holder: nobody else can make one.
pub struct Sole(());
#[cfg(test)]
impl Sole {
    pub(crate) fn of_a_test() -> Self {
        Self(())
    }
}

// ---- the session holder. What a child prints, and how it stands with its input, is W2-E's to add.

/// Whether the children go on once this core is gone. The holder hears it when the store has it, and first of all on each link:
/// what it was told on another one may be from before.
fn says_whether_to_keep(cx: &mut Cx<'_>) {
    let sessions = cx.model.settings.keeps_sessions();
    cx.tell_holder(Sole(()), &ToHolder::Keep { sessions }, Effect::Writes).expect("it always fits");
}

pub fn attached(cx: &mut Cx<'_>, it: Attached) {
    cx.model.terminal.holder.insert((), it.instance);
    says_whether_to_keep(cx);
    let children = it.children.iter().map(|(key, _, record)| (*key, fate(record))).collect();
    cx.tell(News::Attached { holder: it.instance, children });
    for (key, _, record) in &it.children {
        tell_end(cx, *key, record);
    }
}
pub fn holder_gone(cx: &mut Cx<'_>) {
    cx.model.terminal.holder.remove(&());
    cx.tell(News::HolderGone);
}
pub fn holder_has_room(cx: &mut Cx<'_>) {
    cx.tell(News::HolderHasRoom);
}
pub fn holder_said(cx: &mut Cx<'_>, said: ToCore<'_>) {
    match said {
        ToCore::Child { key, record, .. } => {
            cx.tell(News::Started { child: key, fate: fate(&record) });
            tell_end(cx, key, &record);
        }
        // (also of one that it was asked something else about: whoever waits for its start knows)
        ToCore::Refused { key: Some(key), code, .. } => cx.tell(News::Refused { child: key, code }),
        _ => {}
    }
}
fn fate(record: &ChildRecord) -> Fate {
    match record.process {
        Process::Starting => Fate::Starting,
        Process::Failed { step, errno } => Fate::Failed { step, errno },
        Process::Running | Process::Ended { .. } => {
            let program = record.program.expect("one that ran has its process: `ChildRecord::check`");
            Fate::Ran(ProcessId { pid: program.pid.unsigned_abs(), started: program.born })
        }
    }
}
/// (All that it printed comes first: that is W2-E's.)
fn tell_end(cx: &mut Cx<'_>, child: ChildKey, record: &ChildRecord) {
    if let Process::Ended { code, signal, .. } = record.process {
        let exit = code.map(Exit::Code).or(signal.map(Exit::Signal));
        cx.tell(News::Exited { child, exit });
    }
}

/// How large each pane is on a client's screen.
pub fn panes(_: &mut Cx<'_>, _: LinkId, _: Panes) {}
/// What only a client knows of itself.
pub fn facts(cx: &mut Cx<'_>, _: LinkId, it: Facts) {
    // (a terminal has the same colours for all who look. So one of them says what the system is: this machine's own window)
    if let Some(light) = it.light.filter(|_| *cx.caller == Caller::UserHere {}) {
        settings::system_is(cx, light);
    }
}
/// A client shows a terminal from now on.
pub fn attach(_: &mut Cx<'_>, _: LinkId, _: TerminalAttach) {}
pub fn detach(_: &mut Cx<'_>, _: LinkId, _: TerminalDetach) {}

#[derive(Debug, Clone, PartialEq)]
pub struct Child {
    /// What runs in front of the shell.
    program: Option<String>,
    stopping: bool,
}

impl Terminals {
    /// The holder that there is a link to.
    pub fn holder(&self) -> Option<Instance> {
        self.holder.get(&()).copied()
    }
    pub fn running(&self, child: ChildKey) -> Option<&str> {
        self.children.get(&child)?.program.as_deref()
    }
    #[cfg(test)]
    pub(crate) fn put(&mut self, child: ChildKey, program: &str) {
        self.children.insert(child, Child { program: Some(program.into()), stopping: false });
    }
    #[cfg(test)]
    pub(crate) fn is_stopping(&self, child: ChildKey) -> bool {
        self.children.get(&child).is_some_and(|child| child.stopping)
    }
}

/// Ends it. `Exited` follows.
pub fn stop(cx: &mut Cx<'_>, child: ChildKey) {
    if let Some(child) = cx.model.terminal.children.change(&child) {
        child.stopping = true;
    }
}

stubs! {
    desk: HolderReplace HolderRecover HolderRestart;
}

#[cfg(test)]
pub(crate) fn exited(cx: &mut Cx<'_>, child: ChildKey, exit: Exit) {
    cx.model.terminal.children.remove(&child);
    cx.tell(News::Exited { child, exit: Some(exit) });
}
