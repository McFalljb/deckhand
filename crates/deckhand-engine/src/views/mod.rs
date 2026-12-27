//! What each client sees, computed from the model alone. A view is a function of `See`: the model, and who looks.

pub mod pages;
pub mod see;

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::{
    authority::{Is, Target, Verdict, decide, offers},
    caller::Caller,
    command::CommandName,
    frame::Channel,
    id::AgentId,
    message::{CoreMessage, write},
    number::{Count, Serial},
    policy::Reach,
    stream::Streamed,
    version::OrNew,
    view::{ActionsView, ClientView, MIRROR, Selector, ViewDelta, ViewFull, ViewLarge, ViewName, ViewRev, Views, ViewsDelta},
};

pub use see::See;

use serde_json::Value;

use crate::{
    engine::{
        io::{Io, LinkId, Sent},
        tokens::Given,
    },
    model::Model,
};

/// Where the views of a client go.
pub struct To<'a> {
    pub link: LinkId,
    /// Of the core: a revision is of one run.
    pub run: Serial,
    /// `Setup::large_view`.
    pub large: usize,
    pub io: &'a mut dyn Io,
    /// What is too large for a message gets one.
    pub channel: &'a dyn Fn() -> Channel,
}

/// What a client was sent last, and what that was built from. Which views it wants, its link says (`Link::views`).
pub struct Shown {
    views: Views,
    /// For each view it has: the tables that were looked at, and the generation each had. The one under `None` is of who
    /// may see what.
    read: BTreeMap<Option<ViewName>, Read>,
    rev: Count,
    /// It has no room for a change now. It gets everything whole when it has.
    waits: bool,
    /// Each time that one is built.
    #[cfg(test)]
    pub built: Vec<ViewName>,
}
/// Which tables, and the generation each had.
type Read = Vec<(usize, u64)>;

/// Whether somebody may be shown a view at all. What of it is each view's own matter.
fn may_see(see: &See<'_>, view: ViewName) -> bool {
    let is_their_own = matches!(view, ViewName::Client | ViewName::Actions);
    is_for(see.who, view) && (is_their_own || see.who.is_user() || may_look_everywhere(see))
}
/// Whether there is a view for such a caller, however far they may look. (`state.get` has its rows for those who may not look
/// everywhere, too, each asked by itself.)
pub fn is_for(who: &Caller, view: ViewName) -> bool {
    match who {
        Caller::UserHere {} | Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. } => true,
        Caller::Plugin { .. } => view.is_for_plugins(),
        // (whose text was in no file when a core ended is the user's business. v1 told nobody else, too)
        Caller::Agent { .. } | Caller::Script {} => !matches!(view, ViewName::Plugins | ViewName::Recoverable),
        Caller::Sandboxed { .. } | Caller::App { .. } | Caller::TabHost { .. } | Caller::Core {} => false,
    }
}
/// These views as they are now, as far as they are for such a reader at all: for `toolset`, which answers with them.
pub fn build(see: &See<'_>, which: &[ViewName]) -> Views {
    let mut all = Views::default();
    which.iter().filter(|view| is_for(see.who, **view)).for_each(|view| (see.model.domains().views)(*view, see, &mut all));
    all
}
pub(crate) fn may_look_everywhere(see: &See<'_>) -> bool {
    may_look(see, Reach::AllLocal)
}
/// Whether they may look, without being asked for, at something that is so far from them.
pub fn may_look(see: &See<'_>, at: Reach) -> bool {
    decide(see.who.asker(&Given(see.model)), CommandName::StateGet, &Target::new(at, Is::Thing { started: false, taken_over: false })) == Verdict::Allow
}

/// The caller's own view of itself.
pub fn client(see: &See<'_>) -> ClientView {
    ClientView { caller: see.who.clone() }
}
/// What they may do now. A user can always do the same. What an agent, a script or a plugin can do changes with the policy, and
/// whoever has its tools switches them by this.
pub fn actions(see: &See<'_>) -> ActionsView {
    ActionsView { can: offered(see.model, see.who) }
}
/// The commands that they can do something with, at once or after the user's yes. `Welcome` says the same.
pub fn offered(model: &Model, who: &Caller) -> Vec<OrNew<CommandName>> {
    let given = Given(model);
    let asker = who.asker(&given);
    CommandName::ALL.iter().filter(|name| offers(asker, **name)).map(|name| OrNew::Known(*name)).collect()
}

/// Those that somebody asks for, and whether `chat` is narrowed to specific agents (`None` means all).
pub fn select(wanted: &[Selector]) -> (Vec<ViewName>, Option<BTreeSet<AgentId>>) {
    let mut views = vec![];
    let mut all_chats = false;
    let mut only_chats = BTreeSet::new();
    let mut push = |view: ViewName| {
        if !views.contains(&view) {
            views.push(view);
        }
    };
    for selector in wanted {
        match selector {
            Selector::View(one) => {
                if one.view == ViewName::Chat {
                    all_chats = true;
                }
                push(one.view);
            }
            Selector::Mirror(_) => MIRROR.iter().copied().for_each(&mut push),
            Selector::Chat(one) => {
                only_chats.insert(one.agent);
                push(ViewName::Chat);
            }
        }
    }
    let chat_agents = (!all_chats && !only_chats.is_empty()).then_some(only_chats);
    (views, chat_agents)
}
/// Those that somebody asks for.
pub fn named(wanted: &[Selector]) -> Vec<ViewName> {
    select(wanted).0
}

impl Shown {
    /// `rev`: the last one that this client was sent, by whichever link. `waits`: its link has no room yet.
    pub fn of(rev: Count, waits: bool) -> Self {
        Self {
            views: Views::default(),
            read: BTreeMap::new(),
            rev,
            waits,
            #[cfg(test)]
            built: vec![],
        }
    }
    pub fn rev(&self) -> Count {
        self.rev
    }
    pub fn waits(&self) -> bool {
        self.waits
    }

    /// Everything whole: at first, and where a slow reader has room again.
    pub fn all(&mut self, wanted: &[ViewName], chat_agents: Option<&BTreeSet<AgentId>>, see: &See<'_>, to: &mut To<'_>) {
        self.build_all(wanted, chat_agents, see);
        self.rev = next(self.rev);
        self.waits = false;
        self.send_whole(to);
    }
    /// What moved. Built again is only what was built from something that moved. A change is only of what was there and still
    /// is: if a view comes or goes, everything is sent whole.
    pub fn moved(&mut self, wanted: &[ViewName], chat_agents: Option<&BTreeSet<AgentId>>, see: &See<'_>, to: &mut To<'_>) {
        if self.waits {
            return;
        }
        let now = see.model.generations();
        let has_moved = |read: &Read| read.iter().any(|(table, generation)| now[*table] != *generation);
        if self.read.get(&None).is_some_and(has_moved) {
            let before = std::mem::take(&mut self.views);
            self.build_all(wanted, chat_agents, see);
            let moved = (before.there() == self.views.there()).then(|| before.diff(&self.views));
            return self.send_moved(moved, to);
        }
        let (mut old, mut new) = (Views::default(), Views::default());
        let views: Vec<_> = self.read.iter().filter(|(_, read)| has_moved(read)).filter_map(|(view, _)| *view).collect();
        for view in views {
            self.build(view, chat_agents, see, &mut new);
            self.views.take(view, &mut old);
        }
        let moved = (old.there() == new.there()).then(|| old.diff(&new));
        self.read.keys().flatten().for_each(|view| new.take(*view, &mut self.views));
        self.send_moved(moved, to);
    }

    fn build_all(&mut self, wanted: &[ViewName], chat_agents: Option<&BTreeSet<AgentId>>, see: &See<'_>) {
        let mut seen = vec![];
        let who = noting(see.model, || seen = wanted.iter().copied().filter(|view| may_see(see, *view)).collect());
        self.read = BTreeMap::from([(None, who)]);
        let mut views = Views::default();
        seen.into_iter().for_each(|view| self.build(view, chat_agents, see, &mut views));
        self.views = views;
    }
    fn build(&mut self, view: ViewName, chat_agents: Option<&BTreeSet<AgentId>>, see: &See<'_>, into: &mut Views) {
        #[cfg(test)]
        self.built.push(view);
        self.read.insert(Some(view), noting(see.model, || build_view(view, chat_agents, see, into)));
    }
    /// `moved`: `None` if that can't be said as a change.
    fn send_moved(&mut self, moved: Option<Option<ViewsDelta>>, to: &mut To<'_>) {
        let after = self.rev;
        let moved = match moved {
            Some(None) => return,
            Some(Some(moved)) => moved,
            None => {
                self.rev = next(after);
                return self.send_whole(to);
            }
        };
        self.rev = next(after);
        let message = write(&CoreMessage::ViewDelta(ViewDelta { after, at: ViewRev { epoch: to.run, rev: self.rev }, moved }));
        if message.len() > to.large {
            self.send_whole(to);
        } else {
            self.waits = to.io.view(to.link, message, None) == Sent::No;
        }
    }
    fn send_whole(&mut self, to: &mut To<'_>) {
        let at = ViewRev { epoch: to.run, rev: self.rev };
        let message = write(&CoreMessage::ViewFull(ViewFull { at, views: self.views.clone() }));
        if message.len() <= to.large {
            self.waits = to.io.view(to.link, message, None) == Sent::No;
            return;
        }
        let (bytes, channel) = (write(&self.views), (to.channel)());
        let message = write(&CoreMessage::ViewLarge(ViewLarge { at, views: Streamed::new(channel, &bytes) }));
        self.waits = to.io.view(to.link, message, Some((channel, bytes.into()))) == Sent::No;
    }

    /// What was put together from changes is what it would be if it were built now.
    pub fn check(&self, wanted: &[ViewName], chat_agents: Option<&BTreeSet<AgentId>>, see: &See<'_>) {
        if self.waits {
            return;
        }
        let mut fresh = Views::default();
        for view in wanted.iter().filter(|view| may_see(see, **view)) {
            build_view(*view, chat_agents, see, &mut fresh);
        }
        assert_eq!(self.views, fresh, "{:?} sees something old", see.who);
        #[cfg(any(test, feature = "testing"))]
        if crate::engine::testing::probe::stands_in(see.model) {
            return; // (what a stand-in shows is its test's, and no domain knows the agents in it)
        }
        fresh.there().into_iter().for_each(|view| check_names(view, see, &mut fresh));
    }
}
fn build_view(view: ViewName, chat_agents: Option<&BTreeSet<AgentId>>, see: &See<'_>, into: &mut Views) {
    (see.model.domains().views)(view, see, into);
    if view == ViewName::Chat
        && let (Some(only), Some(chat)) = (chat_agents, &mut into.chat)
    {
        chat.0.retain(|agent, _| only.contains(agent));
    }
}
/// Whoever looks is told of no agent that `activity` hides from them, nor of the tab that it is in.
fn check_names(view: ViewName, see: &See<'_>, of: &mut Views) {
    let (mut one, can_name) = (Views::default(), (see.model.domains().names_agents)(view));
    of.take(view, &mut one);
    if can_name && !matches!(see.who, Caller::Agent { .. }) {
        return; // (nobody is hidden from them)
    }
    let mut named = BTreeMap::new();
    each_word(&serde_json::to_value(&one).expect("it is JSON"), &mut |word| {
        let agent = match word.get(..4) {
            Some("agt_") => word.parse().ok(),
            Some("tab_") => word.parse().ok().and_then(|tab| (see.model.above().agents.in_tab)(see.model, tab)),
            _ => None,
        };
        named.extend(agent.map(|agent| (agent, word.to_string())));
    });
    for (agent, word) in named {
        assert!(can_name && (see.model.above().agents.is_shown)(see, agent), "`{view:?}` names {word} to {:?}. Ask `activity::is_shown` for each, and say so in `tables`", see.who);
    }
}
fn each_word(value: &Value, see: &mut impl FnMut(&str)) {
    match value {
        Value::String(word) => see(word),
        Value::Array(list) => list.iter().for_each(|it| each_word(it, see)),
        Value::Object(fields) => fields.iter().for_each(|(name, it)| {
            see(name);
            each_word(it, see);
        }),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}
pub fn next(rev: Count) -> Count {
    Count::new(rev.get() + 1).expect("nobody counts that far")
}

/// Which tables somebody looks at meanwhile.
fn noting(model: &Model, look: impl FnOnce()) -> Read {
    model.take_seen();
    look();
    model.take_seen()
}
