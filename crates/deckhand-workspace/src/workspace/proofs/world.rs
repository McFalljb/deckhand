//! A core for the tests here: this domain and those that it uses. In place of those above it somebody has the Changes tabs, knows of
//! conversations and has texts that aren't saved.

use std::cell::Cell;

use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        Command,
        desk::{Done, TabClose, TabReply},
        files::{ChangesCommit, ChangesDiscard, ChangesList, ChangesListReply, ChangesOpen, ChangesSelect, ChangesStage, ChangesUnstage},
    },
    error::Refusal,
    id::{SessionId, TabId},
    policy::Reach,
    view::{ViewName, Views},
};

use super::{super as workspace, seen_at};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Warning,
        above::Above,
        command::{AnyCommand, by},
        on,
        testing::{Cast, probe},
    },
    launch::{self, Launches},
    model::{Domain, Domains, Part, place::Place, rows::state},
    policy::{self, Policy},
    settings::{self, Settings},
    terminal::{self, Terminals},
    views::See,
    workspace::{AllAbove, Does, Finds, For, InCheckout, IsIn, Reading, Workspace},
};

static DOMAINS: Domains = Domains {
    parts: &[Part::of::<Settings>(), Part::of::<Policy>(), Part::of::<Terminals>(), Part::of::<Launches>(), Part::of::<Workspace>(), Part::of::<ChangesTabs>(), Part::of::<probe::Probe>()],
    commands,
    views,
    names_agents: probe::names_agents,
    above: Above {
        keeping: settings::FOR_ENGINE,
        rights: policy::FOR_ENGINE,
        terminals: terminal::FOR_ENGINE,
        programs: launch::FOR_ENGINE,
        folders: workspace::FOR_ENGINE,
        others: &[&AllAbove::new(&[&Somebody])],
        ..probe::ABOVE
    },
};
static CAST: Cast = Cast { domains: &DOMAINS, is_on: policy::testing::is_on, says: probe::says, at_the_end: policy::testing::check_all };
deckhand_engine::desk!(CAST);

macro_rules! commands {
    ($( $domain:ident: $($command:ident)*; )*) => {
        fn commands(command: &Command) -> Box<dyn AnyCommand + '_> {
            match command {
                $( $( Command::$command(it) => by::<$domain, _>(it), )* )*
                other => probe::command(other).unwrap_or(Box::new(probe::Nobodys)),
            }
        }
    };
}
commands! {
    Settings: SettingSet;
    Workspace: ProjectAdd ProjectSelect ProjectRename ProjectRescan WorkspaceForget WorktreeList FileList FileFind FileSearch FileTreeExpand FileTreeCollapseAll
        FileTreeSetRoot FileTreeFilter FileTreeHideIgnored FileTreePage;
    ChangesTabs: ChangesOpen ChangesList ChangesSelect ChangesStage ChangesUnstage ChangesDiscard ChangesCommit TabClose;
}
fn views(view: ViewName, see: &See<'_>, into: &mut Views) {
    match view {
        ViewName::Projects => into.projects = workspace::projects(see),
        ViewName::FileTree => {
            into.file_tree = workspace::file_tree(see);
            into.file_tree.iter_mut().for_each(|view| workspace::changes_in_file_tree(see, view));
        }
        _ => probe::view(view, see, into),
    }
}

// ---- who knows something of folders

/// It reads one conversation, in this folder, and has a text in that one, if a test says so.
struct Somebody;
thread_local! {
    pub static READS: Cell<Option<&'static str>> = const { Cell::new(None) };
    pub static UNSAVED: Cell<Option<&'static str>> = const { Cell::new(None) };
}
impl workspace::Above for Somebody {
    fn reads_again(&self, cx: &mut Cx<'_>, reading: Reading) -> bool {
        let Some(folder) = READS.get() else { return false };
        workspace::seen_all(cx, reading, vec![seen_at(folder, 5)], Ok(())).unwrap();
        true
    }
    fn unsaved_in(&self, cx: &Cx<'_>, folder: &Place) -> Option<Warning> {
        let text = super::place(UNSAVED.get()?);
        folder.way_to(&text).map(|_| Warning::new(&1, format!("{} has changes that aren't saved.", cx.see().named(&text))))
    }
}

// ---- who has the tabs

state! {
    /// What `viewer` has. Each is for the user, whoever asks: who may what there is shown with that one.
    pub struct ChangesTabs {
        of: Kept<TabId, InCheckout> = "changes_tabs",
    }
}
impl Domain for ChangesTabs {}
const THING: Target = Target::new(Reach::OwnSession, Is::Thing { started: false, taken_over: false });
fn checkout_of(cx: &Cx<'_>, tab: TabId) -> InCheckout {
    cx.model[ChangesTabs].of.get(&tab).cloned().expect("a test opened it")
}
/// For a folder that somebody names, or else that of the session.
fn finds(cx: &Cx<'_>, path: Option<&deckhand_protocol::text::FileArg>, session: Option<SessionId>) -> Result<Finds, Refusal> {
    let folder = path.map(|path| cx.place(path, None)).unwrap_or_else(|| Ok(workspace::worked_in(cx.model, session.expect("one of the two")).expect("it is in a folder").clone()))?;
    workspace::bounds(cx.model, cx.caller, &folder, For::List).map(Finds)
}
impl Handle<ChangesTabs> for ChangesOpen {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(THING)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TabReply> {
        cx.wait(on::work(finds(cx, self.path.as_ref(), self.session)?), Opens(self.session.expect("a test names it")))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Opens(SessionId);
impl Step for Opens {
    type Came = IsIn;
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<IsIn, Refusal>) -> Outcome<TabReply> {
        let IsIn { checkout, file } = came?;
        let open = cx.model[ChangesTabs].of.iter().find(|(_, it)| it.top == checkout.top).map(|(tab, _)| *tab);
        let tab = open.unwrap_or_else(|| cx.new_id());
        cx.model[ChangesTabs].of.insert(tab, checkout.clone());
        workspace::looks_at_changes(cx, &checkout, file);
        Ok(TabReply { tab, session: self.0 }.into())
    }
}
impl Handle<ChangesTabs> for ChangesList {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(THING)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ChangesListReply> {
        match self.tab {
            Some(tab) => workspace::list_changes(cx, checkout_of(cx, tab)),
            None => cx.wait(on::work(finds(cx, self.path.as_ref(), None)?), Lists),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Lists;
impl Step for Lists {
    type Came = IsIn;
    type Reply = ChangesListReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<IsIn, Refusal>) -> Outcome<ChangesListReply> {
        workspace::list_changes(cx, came?.checkout)
    }
}
impl Handle<ChangesTabs> for ChangesDiscard {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        workspace::may_discard(cx, &checkout_of(cx, self.tab), &self.file, self.trash == Some(true)).map(|()| Target::ITSELF)
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        workspace::discard_loses(cx, &checkout_of(cx, self.tab), &self.file)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        workspace::discard(cx, &checkout_of(cx, self.tab), &self.file)
    }
}
macro_rules! hands_on {
    ($($what:ident, $about:expr; |$cx:ident, $of:ident, $it:ident| $does:expr;)*) => {$(
        impl Handle<ChangesTabs> for $what {
            fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
                Ok($about)
            }
            fn run(self, $cx: &mut Cx<'_>) -> Outcome<Done> {
                let ($of, $it) = (&checkout_of($cx, self.tab), self);
                $does
            }
        }
    )*};
}
hands_on! {
    ChangesSelect, Target::ITSELF; |cx, of, it| workspace::select_change(cx, of, it.change);
    ChangesStage, Target::ITSELF; |cx, of, it| workspace::stage(cx, of, &it.file, it.hunk.as_ref(), Does::Stage);
    ChangesUnstage, Target::ITSELF; |cx, of, it| workspace::stage(cx, of, &it.file, it.hunk.as_ref(), Does::Unstage);
    ChangesCommit, Target::ITSELF; |cx, of, it| workspace::commit(cx, of, it.message.as_str());
    TabClose, THING; |cx, of, it| {
        cx.model[ChangesTabs].of.remove(&it.tab);
        workspace::closes_changes(cx, &of.top);
        Ok(Done {}.into())
    };
}
