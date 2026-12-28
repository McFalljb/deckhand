//! **What the engine and the views ask of the domains,** which they can't name: each a function that one of them gives, in a table that
//! the core gets at its start (`Domains::above`). **What stands behind each here is for a test's core without that domain** (`NOBODY`): it
//! shows nobody, and allows nothing. The program's names every one, or it doesn't compile.
//!
//! **Something goes in here only if the engine itself has to ask or tell it. What domains have for each other never does.** It is no news
//! either: a function says who has to do it, and nothing compiles until somebody does, but news that nobody hears is missed without a word.

use std::any::Any;
#[cfg(any(test, feature = "testing"))]
use std::sync::LazyLock;

use deckhand_holder_wire::{ChildKey, Moment, attach::Attached, message::ToCore};
use deckhand_protocol::{
    activity::NeedsUser,
    authority::{AcceptToken, Target},
    caller::Caller,
    command::{
        Command,
        desk::{DocDecision, Done, UnsavedFate},
    },
    error::Refusal,
    frame::Channel,
    id::{AgentId, AskId, DeviceId, DocId, MachineId, ProjectId, SessionId, TabId},
    json::Typed,
    message::{AgentRequest, AppDoor, AppStarts, Facts, Happened, NewsSeen, Panes, PluginRequest, TabNews, TerminalAttach, TerminalDetach, ToApp, Visitor},
    policy::{AgentRights, Policy, Reach, Stranded},
    text::{Secret, Sha256},
    view::NoticeRow,
};

use super::{
    Cx, LinkId, Outcome,
    io::{OnChannel, Where},
};
#[cfg(any(test, feature = "testing"))]
use crate::model::Part;
use crate::{model::Model, views::See};

/// Whoever starts programs, and lets go of them. **Only `launch` has a type that is this** (`scripts/check-rust-domains.py`), and nobody
/// else can make one.
pub trait StartsPrograms {}
/// Whoever else speaks to the session holder, and to a client of its terminals: only `terminal`, likewise.
pub trait SpeaksForTerminals {}

macro_rules! above {
    ($( $(#[$about:meta])* $group:ident: $Group:ident { $( $(#[$m:meta])* fn $name:ident$(<$life:lifetime>)?($($arg:ident: $t:ty),*) $(-> $r:ty)? { $($nobody:tt)* } )* } )*) => {
        #[derive(Clone, Copy)]
        pub struct Above {
            $( $(#[$about])* pub $group: $Group, )*
            /// What a domain itself asks of those above it: each a table whose type is that domain's, so the engine knows none of them (`Model::given`).
            pub others: &'static [&'static (dyn Any + Sync)],
        }
        #[cfg(any(test, feature = "testing"))]
        impl Above {
            pub const NOBODY: Self = Self { $( $group: $Group::NOBODY, )* others: &[] };
            /// The same, but for what these do.
            pub const fn with(mut self, parts: &[Part]) -> Self {
                let mut n = 0;
                while n < parts.len() {
                    match parts[n].for_engine {
                        ForEngine::Nothing => {}
                        $( ForEngine::$Group(it) => self.$group = it, )*
                    }
                    n += 1;
                }
                self
            }
        }
        /// What one domain does of it: `Domain::FOR_ENGINE`.
        #[derive(Clone, Copy)]
        pub enum ForEngine { Nothing, $( $Group($Group) ),* }
        $(
            $(#[$about])*
            #[derive(Clone, Copy)]
            pub struct $Group { $( $(#[$m])* pub $name: $(for<$life>)? fn($($t),*) $(-> $r)? ),* }
            #[cfg(any(test, feature = "testing"))]
            impl $Group {
                #[allow(unused_variables, reason = "the names say what each is given")]
                pub const NOBODY: Self = {
                    $( fn $name$(<$life>)?($($arg: $t),*) $(-> $r)? { $($nobody)* } )*
                    Self { $($name),* }
                };
            }
        )*
    };
}
above! {
    /// What the user set.
    keeping: Keeping {
        /// Whether what runs goes on when Deckhand quits.
        fn keeps_sessions(model: &Model) -> bool { true }
        /// What only a client knows of itself.
        fn facts(cx: &mut Cx<'_>, link: LinkId, it: Facts) {}
    }
    /// What agents and scripts may.
    rights: Rights {
        /// `None`: nobody knows this agent.
        fn stands<'a>(model: &'a Model, agent: &AgentId) -> Result<&'a AgentRights, Option<&'a Stranded>> { Err(None) }
        /// The agent and all its starters are from this machine.
        fn may_ask_here(model: &Model, agent: &AgentId) -> bool { false }
        fn everywhere<'a>(model: &'a Model) -> &'a Policy {
            static STRICTEST: LazyLock<Policy> = LazyLock::new(Policy::unread);
            &STRICTEST
        }
    }
    /// The session holder's children, and who looks at them.
    terminals: Terminals {
        fn attached(cx: &mut Cx<'_>, it: Attached) {}
        fn holder_said(cx: &mut Cx<'_>, said: ToCore<'_>) {}
        fn holder_has_room(cx: &mut Cx<'_>) {}
        fn holder_gone(cx: &mut Cx<'_>) {}
        fn holder_from_another_build(cx: &mut Cx<'_>, pid: i32, sessions: u32) {}
        fn holder_recover_failed(cx: &mut Cx<'_>) {}
        fn says_whether_to_keep(cx: &mut Cx<'_>) {}
        /// This child is a terminal, and the holder is asked to start it.
        fn starts(cx: &mut Cx<'_>, child: ChildKey) {}
        /// When `goes_on` has something to do.
        fn work_at(model: &Model) -> Option<Moment> { None }
        fn goes_on(cx: &mut Cx<'_>) {}
        fn attach(cx: &mut Cx<'_>, link: LinkId, it: TerminalAttach) {}
        fn detach(cx: &mut Cx<'_>, link: LinkId, it: TerminalDetach) {}
        fn said_on(cx: &mut Cx<'_>, link: LinkId, channel: Channel, said: OnChannel) {}
        /// The link has room for more of them.
        fn flows(cx: &mut Cx<'_>, link: LinkId) {}
        fn panes(cx: &mut Cx<'_>, link: LinkId, it: Panes) {}
        /// This core ends, and its programs go on: what they show is kept for the next one. `Some`: something is on its way to the drive,
        /// so this is asked again once a job has ended, or then at the latest.
        fn keeps_screens(cx: &mut Cx<'_>) -> Option<Moment> { None }
    }
    programs: Programs {
        /// Which program got this token.
        fn whose(model: &Model, token: &Sha256) -> Option<ChildKey> { None }
    }
    folders: Folders {
        fn on_disk(cx: &mut Cx<'_>, place: &Where) {}
    }
    /// Texts that are only here.
    texts: Texts {
        fn unsaved(model: &Model) -> Vec<DocId> { vec![] }
        fn decided(cx: &Cx<'_>, doc: DocId, by: &[DocDecision]) -> Result<UnsavedFate, Refusal> { Err(nobody()) }
    }
    agents: Agents {
        fn in_tab(model: &Model, tab: TabId) -> Option<AgentId> { None }
        fn is_shown(see: &See<'_>, agent: AgentId) -> bool { false }
        fn is_tab_shown(see: &See<'_>, tab: TabId) -> bool { false }
        /// What this reader may know of it.
        fn event_for(see: &See<'_>, what: &mut Happened) {}
        /// This agent is held up by a question of the engine's, and then no more.
        fn asked(cx: &mut Cx<'_>, agent: AgentId, what: NeedsUser) {}
        fn answered(cx: &mut Cx<'_>, agent: AgentId, ask: AskId) {}
        fn news_seen(cx: &mut Cx<'_>, agent: AgentId, link: LinkId, it: NewsSeen) {}
    }
    tabs: Tabs {
        fn session_of(model: &Model, tab: TabId) -> Option<SessionId> { None }
        fn project_of(model: &Model, session: SessionId) -> Option<ProjectId> { None }
    }
    /// What the window has in its tabs.
    apps: Apps {
        /// Where the app of this tab draws, once that is known.
        fn door(model: &Model, tab: TabId) -> Option<AppDoor> { None }
        fn app_said(cx: &mut Cx<'_>, from: LinkId, tab: TabId, line: &[u8]) {}
        fn report(cx: &mut Cx<'_>, it: TabNews) {}
        fn starts(cx: &mut Cx<'_>, it: AppStarts) {}
        fn to_app(cx: &mut Cx<'_>, it: ToApp) {}
    }
    browsers: Browsers {
        fn lets_in(model: &Model, device: &DeviceId, key: &Secret) -> Result<(), Refusal> { Err(nobody()) }
    }
    machines: Machines {
        fn lets_in(model: &Model, machine: MachineId) -> Result<(), Refusal> { Err(nobody()) }
        /// What this command of another machine's things is about.
        fn about(model: &Model, machine: MachineId, command: &Command) -> Target { Target::new(Reach::PairedMachines, super::command::unknown(command.name())) }
        fn warning(model: &Model, machine: MachineId, command: &Command) -> Option<super::Warning> { None }
        /// Has the other machine do it.
        fn pass_on(cx: &mut Cx<'_>, machine: MachineId, command: &Command) -> Outcome<Typed> { Err(nobody()) }
        fn visitor(cx: &mut Cx<'_>, from: &Caller, it: Visitor) -> Result<(), Refusal> { Err(nobody()) }
        fn plugin_command(model: &Model, from: &Caller, it: &PluginRequest) -> Result<Caller, Refusal> { Err(nobody()) }
        fn answer(cx: &mut Cx<'_>, ask: AskId, yes: Option<AcceptToken>) -> Option<Outcome<Done>> { None }
        /// Which agent of that machine asks here.
        fn agent_command(cx: &mut Cx<'_>, from: &Caller, it: &AgentRequest) -> Result<Caller, Refusal> { Err(nobody()) }
    }
    bell: Bell {
        /// Which of its entries a reader in this session is shown.
        fn shows<'a>(see: See<'a>, own: Option<SessionId>, about: Reach) -> Box<dyn Fn(&NoticeRow) -> bool + 'a> { Box::new(|_| false) }
    }
}
#[cfg(any(test, feature = "testing"))]
fn nobody() -> Refusal {
    Refusal::new(deckhand_protocol::error::ErrorCode::NotAccepting, "Nobody here does that.")
}
