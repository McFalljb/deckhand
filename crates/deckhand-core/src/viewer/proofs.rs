//! Which checkout a Changes tab is of, who gets at it, and that each of its commands does its own there, by the real git in a temporary
//! folder. What comes of all that, `workspace` shows.

use std::{fs, path::PathBuf, process::Command as Program, time::Duration};

use deckhand_protocol::{
    caller::AgentRole,
    command::{
        Command, CommandArgs,
        desk::{ConfirmAccept, TabClose},
        files::{ChangeScope, ChangedFile, ChangesCommit, ChangesDiscard, ChangesList, ChangesListReply, ChangesOpen, ChangesSelect, ChangesStage, ChangesUnstage, GitState, SelectedChange, Staged},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ProjectId, SessionId, TabId},
    message::{CoreMessage, Finally, Finished, ResultMessage, Said},
    policy::{Control, Level, PolicyChange, PolicyControl, PolicyReach, Reach},
    text::{FileArg, Text},
};

use crate::{
    engine::{
        testing::{Desk, HOME, Someone, for_agent, is_on},
        tokens::Token,
    },
    launch,
    model::place::Place,
    sessions,
    workspace::{self, OpenIn, testing},
};

/// `/w/site` is a repository and a project, and session 1 is there. In it `a.txt` and `sub/b.txt` are committed, and others now.
struct Machine {
    desk: Desk,
    window: Someone,
    site: ProjectId,
    root: PathBuf,
    _folder: tempfile::TempDir,
}
impl Machine {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        for folder in [&HOME[1..], "w/site/sub"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let mut desk = Desk::on_this_machine(&root);
        let home = root.join(&HOME[1..]).to_str().unwrap().to_owned();
        let theirs = [("HOME", home), ("PATH", std::env::var("PATH").unwrap()), ("GIT_CONFIG_NOSYSTEM", "1".into())];
        desk.does(|cx| launch::users_environment(cx, theirs.map(|(name, is)| (name.to_owned(), is)).into()));
        let mut window = desk.window();
        let site = testing::adds(&mut desk, &mut window, root.join("w/site").to_str().unwrap()).unwrap();
        let mut it = Self { desk, window, site, root, _folder: folder };
        it.git(&["init", "-q"]);
        for (name, is) in [("user.name", "t"), ("user.email", "t@example.invalid"), ("commit.gpgsign", "false")] {
            it.git(&["config", name, is]);
        }
        it.writes("a\n");
        it.git(&["add", "."]);
        it.git(&["commit", "-qm", "first"]);
        it.writes("b\n");
        it.session(1, "w/site", None);
        it
    }
    fn writes(&self, text: &str) {
        ["a.txt", "sub/b.txt"].iter().for_each(|file| fs::write(self.root.join("w/site").join(file), text).unwrap());
    }
    fn git(&self, args: &[&str]) -> String {
        let mut git = Program::new("git");
        git.env_clear().env("PATH", std::env::var_os("PATH").unwrap()).env("HOME", self.root.join(&HOME[1..])).env("GIT_CONFIG_NOSYSTEM", "1");
        let did = git.current_dir(self.root.join("w/site")).args(args).output().expect("there is a git");
        assert!(did.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&did.stderr));
        String::from_utf8(did.stdout).unwrap()
    }
    fn path(&self, path: &str) -> FileArg {
        FileArg::new(self.root.join(path).to_str().unwrap()).unwrap()
    }
    /// It is in this folder, and has a tab.
    fn session(&mut self, n: u64, folder: &str, project: Option<ProjectId>) {
        let folder = Place::new(self.path(folder).as_str()).unwrap();
        self.desk.does(|cx| {
            sessions::put(cx, TabId::here(90 + n), SessionId::here(n), "sh", None);
            workspace::works_in(cx, SessionId::here(n), Some(OpenIn { folder, project, alone: false }));
        });
    }
    /// An agent in session 3, which is in this project's folder. It reaches no farther than its own session.
    fn confined(&mut self, folder: &str, project: ProjectId) -> Someone {
        self.session(3, folder, Some(project));
        let role = AgentRole::TabAgent;
        let may = [PolicyChange::Control(PolicyControl { role, control: Control::Workspace }), PolicyChange::Reach(PolicyReach { role, reach: Reach::OwnSession })];
        self.desk.does(|cx| is_on(cx, AgentId::here(2), project, Level::Strict, may));
        self.desk.program(Token { session: Some(SessionId::here(3)), tab: Some(TabId::here(93)), ..for_agent(2) })
    }
    /// All that workers do now.
    fn works(&mut self) {
        for _ in 0..200 {
            let slot = self.desk.there.0.borrow().jobs.keys().next().copied();
            let Some(slot) = slot else { return };
            self.desk.works_in(slot, false);
        }
        panic!("it never ends");
    }
    /// What a command comes to, and the question that was agreed to.
    fn asks<C: CommandArgs + Into<Command>>(&mut self, who: &mut Someone, command: C) -> (Result<C::Reply, Refusal>, Option<String>) {
        self.desk.hears(who);
        self.desk.asks(who, command);
        let mut question = None;
        for _ in 0..20 {
            for message in self.desk.hears(who) {
                match message {
                    CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) if question.is_none() => return (answer.read::<C>(), None),
                    CoreMessage::Finished(Finished { answer, .. }) => return (answer.read::<C>(), question),
                    CoreMessage::Result(ResultMessage { result: Said::NeedsConfirmation(it), .. }) => {
                        question = Some(it.summary.to_string());
                        self.desk.asks(who, ConfirmAccept { ask: it.ask, token: it.token.expect("they are the user") });
                    }
                    _ => {}
                }
            }
            self.works();
            self.desk.later(Duration::from_millis(500));
        }
        panic!("no answer");
    }
    fn does<C: CommandArgs + Into<Command>>(&mut self, command: C) -> Result<C::Reply, Refusal> {
        let mut window = self.window.clone();
        let (did, _) = self.asks(&mut window, command);
        self.window = window;
        self.works();
        self.desk.later(Duration::from_secs(2));
        self.works();
        did
    }
    fn list(&mut self, tab: TabId) -> Vec<(String, Staged)> {
        let list = self.does(ChangesList { tab: Some(tab), path: None }).unwrap();
        list.files.into_iter().map(|it| (it.file.path, it.staged)).collect()
    }
}
fn names(list: &ChangesListReply) -> Vec<&str> {
    list.files.iter().map(|it| it.file.path.as_str()).collect()
}
fn modified(path: &str) -> ChangedFile {
    ChangedFile { path: path.into(), state: GitState::Modified }
}

#[test]
fn each_command_does_its_own_to_the_checkout_of_its_tab() {
    let mut it = Machine::new();
    let opens = |path| ChangesOpen { session: Some(SessionId::here(1)), path };
    let tab = it.does(opens(None)).unwrap().tab;
    let of_a_file = it.path("w/site/sub/b.txt");
    assert_eq!(it.does(opens(Some(of_a_file))).unwrap().tab, tab, "another way to the same checkout");
    let is = |a, b| vec![("a.txt".to_owned(), a), ("sub/b.txt".to_owned(), b)];
    assert_eq!(it.list(tab), is(Staged::None, Staged::None));

    it.does(ChangesSelect { tab, change: SelectedChange { file: modified("a.txt"), scope: ChangeScope::Uncommitted, staged: false } }).unwrap();
    assert_eq!(it.does(ChangesSelect { tab, change: SelectedChange { file: modified("c.txt"), scope: ChangeScope::Uncommitted, staged: false } }).unwrap_err().code(), ErrorCode::Stale);
    it.does(ChangesStage { tab, file: modified("a.txt"), hunk: None }).unwrap();
    it.does(ChangesStage { tab, file: modified("sub/b.txt"), hunk: None }).unwrap();
    assert_eq!(it.list(tab), is(Staged::All, Staged::All));
    it.does(ChangesUnstage { tab, file: modified("a.txt"), hunk: None }).unwrap();
    assert_eq!(it.list(tab), is(Staged::None, Staged::All));
    it.does(ChangesCommit { tab, message: Text::new("second").unwrap() }).unwrap();
    assert_eq!(it.git(&["log", "--format=%s"]), "second\nfirst\n");

    let mut window = it.window.clone();
    let (did, question) = it.asks(&mut window, ChangesDiscard { tab, file: modified("a.txt"), trash: None });
    it.window = window;
    assert!(did.is_ok() && question.unwrap().contains("a.txt"));
    assert_eq!(it.git(&["status", "--porcelain"]), "");

    // Its tab goes, and with it whatever is known of it
    let shell = TabId::here(91);
    assert_eq!(it.does(ChangesList { tab: Some(shell), path: None }).unwrap_err().code(), ErrorCode::WrongKind);
    it.does(TabClose { tab, comments: None, unsaved: None }).unwrap();
    assert_eq!(it.does(ChangesList { tab: Some(tab), path: None }).unwrap_err().code(), ErrorCode::NotFound);
    assert_ne!(it.does(opens(None)).unwrap().tab, tab);
}
#[test]
fn confined_agent_in_subfolder_project_cannot_read_parent_project_changes() {
    let mut it = Machine::new();
    let (mut window, sub) = (it.window.clone(), it.path("w/site/sub"));
    let sub = testing::adds(&mut it.desk, &mut window, sub.as_str()).unwrap();
    let mut agent = it.confined("w/site/sub", sub);
    assert_eq!(names(&it.asks(&mut agent, ChangesList { tab: None, path: None }).0.unwrap()), ["b.txt"]);
    // One that may reach farther says so
    let path = Some(it.path("w/site"));
    assert_eq!(it.asks(&mut agent, ChangesList { tab: None, path }).0.unwrap_err().code(), ErrorCode::OutOfReach);
}
/// What is changed where Atlas works is for the user, and each agent sees what is changed in its own session, also by a folder in it.
#[test]
fn atlas_session_guarded_and_own_session_agent_can_list_changes() {
    let mut it = Machine::new();
    let (mut atlas, folder) = (SessionId::here(1), Place::new(it.path("w/site").as_str()).unwrap());
    it.desk.does(|cx| {
        // (the first number is of the session that the test has made by hand)
        _ = cx.new_id::<deckhand_protocol::id::Session>();
        atlas = sessions::begin(cx, true);
        workspace::works_in(cx, atlas, Some(OpenIn { folder, project: None, alone: false }));
    });
    let mut agent = it.confined("w/site", it.site);
    assert_eq!(it.asks(&mut agent, ChangesOpen { session: Some(atlas), path: None }).0.unwrap_err().code(), ErrorCode::UserOnly);
    for path in [None, Some(FileArg::new("sub").unwrap())] {
        assert_eq!(names(&it.asks(&mut agent, ChangesList { tab: None, path }).0.unwrap()), ["a.txt", "sub/b.txt"]);
    }
}
