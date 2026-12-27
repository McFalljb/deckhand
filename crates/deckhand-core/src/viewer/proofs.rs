//! Which checkout a Changes tab is of, who gets at it, and that each of its commands does its own there, by the real git in a temporary
//! folder. What comes of all that, `workspace` shows.

use std::{fs, path::PathBuf, process::Command as Program, time::Duration};

use deckhand_protocol::{
    caller::AgentRole,
    command::{
        Command, CommandArgs,
        desk::{ConfirmAccept, Direction, DocDecision, LeftTab, PaneContent, PaneSplit, SessionFocus, TabClose, TabFocus, TabMove, UnsavedFate, ViewLeftTab, WorkspaceOpen},
        files::{
            ChangeScope, ChangedFile, ChangesCommit, ChangesDiffFile, ChangesDiscard, ChangesList, ChangesListReply, ChangesOpen, ChangesSelect, ChangesStage, ChangesUnstage, CompareWith, DocChange,
            DocEdit, DocFollowLink, DocGoto, DocInTab, DocOpen, DocOpenMarkdown, DocOpenReply, DocScroll, DocTarget, DocViewSource, DocWrap, FileOpen, FileShow, FileTreeFilter, FileTreeReveal,
            GitState, SelectedChange, Staged,
        },
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ProjectId, SessionId, TabId},
    message::{CallWhat, CoreMessage, Finally, Finished, ResultMessage, Said},
    number::Positive,
    policy::{Control, Level, PolicyChange, PolicyControl, PolicyReach, Reach},
    text::{FileArg, Heading, Line, Text, WebAddress},
    view::{DocView, TabShows, ViewName},
};

use crate::{
    engine::{
        testing::{Desk, HOME, Heard, Someone, finished, for_agent, is_on},
        tokens::Token,
    },
    launch,
    model::place::Place,
    sessions::{self, Sessions, Side},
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
        it.desk.does(|cx| _ = cx.new_id::<deckhand_protocol::id::Session>());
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
            sessions::works_in(cx, SessionId::here(n), OpenIn { folder, project, alone: false });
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
        atlas = sessions::begin(cx, true);
        workspace::works_in(cx, atlas, Some(OpenIn { folder, project: None, alone: false }));
    });
    let mut agent = it.confined("w/site", it.site);
    assert_eq!(it.asks(&mut agent, ChangesOpen { session: Some(atlas), path: None }).0.unwrap_err().code(), ErrorCode::UserOnly);
    for path in [None, Some(FileArg::new("sub").unwrap())] {
        assert_eq!(names(&it.asks(&mut agent, ChangesList { tab: None, path }).0.unwrap()), ["a.txt", "sub/b.txt"]);
    }
}

fn file(path: &str) -> FileOpen {
    FileOpen { path: FileArg::new(path).unwrap(), session: Some(SessionId::here(1)), line: None, column: None, preview: None, background: None, unsaved: None }
}
fn markdown(session: SessionId) -> DocOpenMarkdown {
    DocOpenMarkdown { session: Some(session), path: Some(FileArg::new("plan.md").unwrap()), anchor: None }
}
fn shown(path: &str) -> FileShow {
    FileShow { path: FileArg::new(path).unwrap(), session: None, line: None, anchor: None, press: None }
}
fn close(tab: TabId) -> TabClose {
    TabClose { tab, comments: None, unsaved: None }
}
impl Machine {
    fn watch(&mut self) {
        self.desk.watch(&mut self.window, &[ViewName::Desk, ViewName::Tabs, ViewName::Panes, ViewName::FileTree]);
        self.works();
        self.desk.hears(&mut self.window);
    }
    fn location(&self, tab: TabId) -> (Side, deckhand_protocol::id::PaneId) {
        let sessions = &self.desk.model()[Sessions];
        let layout = sessions.layout(sessions.tab(tab).unwrap().session).unwrap();
        let pane = layout.pane_of(tab).unwrap();
        (layout.side_of(pane).unwrap(), pane)
    }
    fn read(&mut self, tab: TabId) -> DocOpenReply {
        self.desk.asks(&mut self.window, DocOpen { target: DocTarget::Tab(DocInTab { tab }), attach: Some(true), interactive: None });
        self.works();
        let answers = self.desk.hears_until(&mut self.window, |it| matches!(it, CoreMessage::Finished(_)));
        let Some(CoreMessage::Finished(result)) = answers.last() else { panic!("{answers:?}") };
        let opened = result.answer.clone().read::<DocOpen>().unwrap();
        assert_eq!(self.desk.bytes(self.window.link, &opened.text), b"b\n");
        opened
    }
    fn active(&mut self) -> Option<TabId> {
        self.desk.hears(&mut self.window);
        self.window.views.views().desk.as_ref().unwrap().tab
    }
}

#[test]
fn only_the_user_moves_a_preview_to_files_with_its_place() {
    let mut it = Machine::new();
    fs::write(it.root.join("w/site/plan.md"), "# Plan").unwrap();
    let (session, own, other) = (SessionId::here(3), TabId::here(93), TabId::here(94));
    let mut agent = it.confined("w/site", it.site);
    it.desk.does(|cx| sessions::put(cx, other, session, "sh", None));
    it.watch();
    it.does(SessionFocus { session }).unwrap();
    let pane = it.location(own).1;
    it.does(PaneSplit { direction: Direction::Right, content: PaneContent::Move(other), pane: Some(pane), focus: Some(true) }).unwrap();
    assert_eq!(it.active(), Some(other));
    let invalid = FileShow { press: Some(42u32.into()), ..shown("plan.md") };
    assert_eq!(it.asks(&mut agent, invalid).0.unwrap_err().code(), ErrorCode::Stale);
    let reply = it.asks(&mut agent, shown("plan.md")).0.unwrap();
    assert_eq!((reply.shown_as, reply.already_open), (DocView::Page, false));
    let tab = reply.tab;
    assert_eq!(it.location(tab), (Side::Main, pane));
    assert_eq!(it.desk.model()[Sessions].sight(session, sessions::Viewer::Window).unwrap().shows(pane), Some(own));
    assert_eq!(it.active(), Some(other));
    it.does(DocScroll { tab, line: Positive::new(73), anchor: None }).unwrap();
    let editor = it.does(FileOpen { session: Some(session), ..file("a.txt") }).unwrap().tab;
    assert_eq!(it.location(editor).0, Side::Files);
    assert_eq!(it.active(), Some(editor));
    let in_files = it.does(markdown(session)).unwrap().tab;
    assert_eq!(in_files, tab);
    assert_eq!(it.location(in_files), it.location(editor));
    assert_eq!(it.desk.model()[super::Viewer].pages.get(&tab).unwrap().position.line, Positive::new(73));
    it.does(TabFocus { tab: other }).unwrap();
    let again = it.asks(&mut agent, FileShow { anchor: Some(Heading::new("plan").unwrap()), ..shown("plan.md") }).0.unwrap();
    assert_eq!(it.desk.model()[super::Viewer].pages.get(&tab).unwrap().position.line, Positive::new(73));
    assert!(!it.desk.hears(&mut it.window).iter().any(|it| matches!(it, CoreMessage::Call(call) if matches!(call.what, CallWhat::GoTo(_)))));
    assert!(again.already_open);
    assert_eq!(again.tab, tab);
    assert_eq!(it.location(tab), it.location(editor));
    assert_eq!(it.active(), Some(other));
    let new = it.asks(&mut agent, shown("sub/b.txt")).0.unwrap();
    assert_eq!(it.location(new.tab), it.location(editor), "wrong tree falls back to the Files pane");
    assert_eq!(it.active(), Some(other));
}

#[test]
fn an_open_in_flight_follows_the_agent_not_the_old_pane() {
    let mut it = Machine::new();
    fs::write(it.root.join("w/site/plan.md"), "# Plan").unwrap();
    let (session, own, other) = (SessionId::here(3), TabId::here(93), TabId::here(94));
    let mut agent = it.confined("w/site", it.site);
    it.desk.does(|cx| sessions::put(cx, other, session, "sh", None));
    it.watch();
    it.does(SessionFocus { session }).unwrap();
    let from = it.location(own).1;
    let to = it.does(PaneSplit { direction: Direction::Right, content: PaneContent::Move(other), pane: Some(from), focus: Some(true) }).unwrap().pane;
    it.desk.asks(&mut agent, shown("plan.md"));
    it.desk.asks(&mut it.window, TabMove { tab: own, pane: to, index: None });
    it.desk.hears(&mut it.window);
    assert_eq!(it.location(own).1, to);
    it.works();
    let CoreMessage::Finished(result) = it.desk.hears(&mut agent).pop().unwrap() else { panic!("no file") };
    let opened = result.answer.read::<FileShow>().unwrap();
    assert_eq!(it.location(opened.tab), (Side::Main, to));
    assert_ne!(it.active(), Some(opened.tab));
}

#[test]
fn the_editor_keeps_its_document_and_position_but_a_replaced_preview_is_gone() {
    let mut it = Machine::new();
    it.watch();
    let first = it.does(FileOpen { preview: Some(true), ..file("a.txt") }).unwrap().tab;
    it.read(first);
    let tab = it.does(FileOpen { preview: Some(true), line: Positive::new(8), column: Positive::new(2), ..file("sub/b.txt") }).unwrap().tab;
    assert_ne!(first, tab);
    assert_eq!(it.does(DocWrap { tab: first, on: true }).unwrap_err().code(), ErrorCode::NotFound);
    let state = |it: &Machine| it.desk.model()[super::Viewer].pages.get(&tab).unwrap().clone();
    assert_eq!((state(&it).position.line, state(&it).position.column), (Positive::new(8), Positive::new(2)));
    it.does(DocWrap { tab, on: true }).unwrap();
    it.does(DocGoto { tab, line: Positive::new(11).unwrap(), column: None }).unwrap();
    assert_eq!((state(&it).position.line, state(&it).position.column, state(&it).wrap), (Positive::new(11), None, Some(true)));
    let opened = it.read(tab);
    let was = state(&it);
    assert_eq!(it.does(file("sub/b.txt")).unwrap().tab, tab);
    assert_eq!(state(&it), was);
    let row = &it.window.views.views().tabs.as_ref().unwrap().0[&tab];
    assert!(!row.preview);
    assert!(matches!(&row.shows, TabShows::Doc(doc) if doc.doc == Some(opened.doc) && doc.view == DocView::Editor));
    assert_eq!(it.does(DocViewSource { tab, source: true }).unwrap_err().code(), ErrorCode::WrongKind);
    assert_eq!(it.does(DocGoto { tab: TabId::here(91), line: Positive::new(1).unwrap(), column: None }).unwrap_err().code(), ErrorCode::NotFound);
    assert_eq!(state(&it), was);
}

#[test]
fn a_relative_link_stays_inside_the_folder_even_through_a_link_on_disk() {
    let mut it = Machine::new();
    for name in ["plan.md", "more notes.md", "acp_token.json", "../elsewhere.txt"] {
        fs::write(it.root.join("w/site").join(name), "# Plan").unwrap();
    }
    std::os::unix::fs::symlink("../elsewhere.txt", it.root.join("w/site/away")).unwrap();
    std::os::unix::fs::symlink("acp_token.json", it.root.join("w/site/disguise")).unwrap();
    it.watch();
    let tab = it.does(markdown(SessionId::here(1))).unwrap().tab;
    let follow = |url: &str| DocFollowLink { tab, url: WebAddress::new(url).unwrap() };
    for url in ["https://example.invalid", "data:text/plain,b", "%66ile%3A/a", "//somewhere", "../elsewhere.txt", "%2e%2e/elsewhere.txt", "away", "acp_token.json", "disguise"] {
        assert!(it.does(follow(url)).is_err(), "{url}");
        assert_eq!(it.active(), Some(tab));
    }
    assert_eq!(it.does(file("acp_token.json")).unwrap_err().code(), ErrorCode::CredentialsFile);
    assert_eq!(it.does(follow("#plan")).unwrap().tab, Some(tab));
    assert_eq!(it.desk.model()[super::Viewer].pages.get(&tab).unwrap().position.anchor, Some(Heading::new("plan").unwrap()));
    let next = it.does(follow("./more%20notes.md#plan")).unwrap().tab.unwrap();
    it.does(DocViewSource { tab: next, source: true }).unwrap();
    assert!(matches!(&it.window.views.views().tabs.as_ref().unwrap().0[&next].shows, TabShows::Doc(doc) if doc.view == DocView::Editor));
    it.does(DocViewSource { tab: next, source: false }).unwrap();
    let text = it.does(follow("sub/b.txt#L3")).unwrap().tab.unwrap();
    assert_eq!(it.desk.model()[super::Viewer].pages.get(&text).unwrap().position.line, Positive::new(3));
    assert_eq!(it.does(file("sub/b.txt")).unwrap().tab, text);
}

#[test]
fn revealing_opens_the_path_and_never_follows_it_out_of_the_tree() {
    let mut it = Machine::new();
    fs::write(it.root.join("w/outside"), "outside").unwrap();
    std::os::unix::fs::symlink("../outside", it.root.join("w/site/away")).unwrap();
    it.watch();
    let tab = it.does(file("sub/b.txt")).unwrap().tab;
    it.does(FileTreeFilter { text: Line::new("other").unwrap() }).unwrap();
    let reveal = |name: &str| FileTreeReveal { path: Some(FileArg::new(name).unwrap()), tab: None };
    assert_eq!(it.does(reveal("away")).unwrap_err().code(), ErrorCode::OutsideProject);
    assert!(it.does(reveal("../outside")).is_err());
    assert_eq!(it.window.views.views().file_tree.as_ref().unwrap().filter.as_str(), "other");
    it.does(FileTreeReveal { path: None, tab: Some(tab) }).unwrap();
    it.desk.hears(&mut it.window);
    let tree = it.window.views.views().file_tree.as_ref().unwrap();
    assert!(tree.filter.as_str().is_empty());
    assert_eq!(tree.expanded, [it.path("w/site/sub")]);
    assert!(tree.tree.rows.iter().any(|row| row.name == "b.txt" && row.depth == 1));
}

#[test]
fn comparisons_use_the_editors_file_and_the_requested_version() {
    let mut it = Machine::new();
    it.watch();
    let tab = it.does(file("sub/b.txt")).unwrap().tab;
    let diff = |with| ChangesDiffFile { tab, with };
    let disk = it.does(diff(CompareWith::Disk)).unwrap().tab;
    assert_eq!(it.does(diff(CompareWith::Disk)).unwrap().tab, disk);
    let recovery = it.does(diff(CompareWith::Recovery)).unwrap().tab;
    assert_ne!(disk, recovery);
    let row = &it.window.views.views().tabs.as_ref().unwrap().0[&recovery];
    assert!(matches!(&row.shows, TabShows::Doc(doc) if doc.compared_with == Some(CompareWith::Recovery) && doc.view == DocView::Diff));
    let changes = it.does(diff(CompareWith::Head)).unwrap().tab;
    assert_eq!(it.active(), Some(changes));
    assert_eq!(it.window.views.views().file_tree.as_ref().unwrap().selected.as_ref().unwrap().file.path, "sub/b.txt");
    it.does(ChangesStage { tab: changes, file: modified("sub/b.txt"), hunk: None }).unwrap();
    assert_eq!(it.does(diff(CompareWith::Head)).unwrap().tab, changes);
    assert_eq!(it.list(changes)[1], ("sub/b.txt".into(), Staged::All));
    assert_eq!(it.does(ChangesDiffFile { tab: changes, with: CompareWith::Head }).unwrap_err().code(), ErrorCode::NotFound);
}

#[test]
fn only_files_in_a_folder_or_project_but_no_files_side_for_atlas() {
    let mut it = Machine::new();
    fs::create_dir(it.root.join("loose")).unwrap();
    fs::write(it.root.join("loose/plan.md"), "# Plan").unwrap();
    it.watch();
    assert_eq!(it.does(WorkspaceOpen { path: it.path("w/site/.git") }).unwrap_err().code(), ErrorCode::OutsideProject);
    let folder = WorkspaceOpen { path: it.path("loose") };
    let loose = it.does(folder.clone()).unwrap().session;
    assert_eq!(it.does(folder).unwrap().session, loose);
    assert_eq!(it.window.views.views().file_tree.as_ref().unwrap().root, it.path("loose"));
    it.does(ViewLeftTab { tab: LeftTab::Sessions, keep_layout: None }).unwrap();
    let tab = it.does(markdown(loose)).unwrap().tab;
    assert_eq!(it.location(tab).0, Side::Files);
    let main = it.desk.model()[Sessions].layout(loose).unwrap().panes_of(Side::Main).next().unwrap();
    assert_eq!(it.does(TabMove { tab, pane: main, index: None }).unwrap_err().code(), ErrorCode::WrongKind);
    let project = it.does(WorkspaceOpen { path: it.path("w/site") }).unwrap().session;
    assert_ne!(project, loose);
    let opened = it.does(WorkspaceOpen { path: it.path("w/site/a.txt") }).unwrap();
    assert_eq!(opened.session, project);
    assert_eq!(it.active(), opened.tab);
    assert_eq!(it.window.views.views().file_tree.as_ref().unwrap().root, it.path("w/site"));
    it.does(close(tab)).unwrap();
    assert!(it.desk.model()[Sessions].session(loose).is_err());
    let folder = Place::new(it.path("w/site").as_str()).unwrap();
    let atlas = it
        .desk
        .tries(|cx| {
            let id = sessions::begin(cx, true);
            sessions::works_in(cx, id, OpenIn { folder, project: None, alone: false });
            Ok(id)
        })
        .unwrap();
    let tab = it.does(FileOpen { session: Some(atlas), ..file("a.txt") }).unwrap().tab;
    assert_eq!(it.location(tab).0, Side::Main);
}

#[test]
fn a_closed_tab_is_not_a_source_for_a_late_link() {
    let mut it = Machine::new();
    fs::write(it.root.join("w/site/plan.md"), "# Plan").unwrap();
    it.watch();
    let tab = it.does(markdown(SessionId::here(1))).unwrap().tab;
    let mut other = it.desk.another_user();
    it.desk.asks(&mut other, DocFollowLink { tab, url: WebAddress::new("sub/b.txt").unwrap() });
    it.does(close(tab)).unwrap();
    assert_eq!(it.desk.heard(&mut other), [Heard::Pending, finished(Heard::Refused(ErrorCode::NotFound))]);
    assert_eq!(it.window.views.views().tabs.as_ref().unwrap().0.len(), 1);
    assert_eq!(it.does(DocScroll { tab, line: Positive::new(1), anchor: None }).unwrap_err().code(), ErrorCode::NotFound);
}

#[test]
fn a_late_reopen_cannot_resurrect_the_document_that_was_closed() {
    let mut it = Machine::new();
    it.watch();
    let tab = it.does(file("a.txt")).unwrap().tab;
    let mut other = it.desk.another_user();
    it.desk.asks(&mut other, file("a.txt"));
    it.does(close(tab)).unwrap();
    assert_eq!(it.desk.heard(&mut other), [Heard::Pending, finished(Heard::Refused(ErrorCode::Stale))]);
    assert_eq!(it.window.views.views().tabs.as_ref().unwrap().0.len(), 1);
}

#[test]
fn an_editor_whose_page_is_missing_is_stale() {
    let mut it = Machine::new();
    let tab = it.does(file("a.txt")).unwrap().tab;
    // The session was restored but the tab's document row was unreadable.
    it.desk.does(|cx| _ = cx.model[super::Viewer].pages.remove(&tab));
    assert_eq!(it.does(DocWrap { tab, on: true }).unwrap_err().code(), ErrorCode::Stale);
}

/// The same three placements as persist_ide_preview_keeps_its_set, across two cold starts.
#[test]
fn the_ide_split_the_session_preview_and_atlas_keep_their_places() {
    let mut it = Machine::new();
    for name in ["plan.md", "read.md"] {
        fs::write(it.root.join("w/site").join(name), "# Plan").unwrap();
    }
    let session = SessionId::here(1);
    let beside = it.does(markdown(session)).unwrap().tab;
    let code = it.does(file("a.txt")).unwrap().tab;
    let split = it.does(DocOpenMarkdown { path: Some(FileArg::new("read.md").unwrap()), ..markdown(session) }).unwrap().tab;
    let pane = it.does(PaneSplit { direction: Direction::Right, content: PaneContent::Move(split), pane: Some(it.location(code).1), focus: Some(true) }).unwrap().pane;
    it.does(DocScroll { tab: split, line: Positive::new(27), anchor: None }).unwrap();
    let folder = Place::new(it.path("w/site").as_str()).unwrap();
    let atlas = it
        .desk
        .tries(|cx| {
            let id = sessions::begin(cx, true);
            sessions::works_in(cx, id, OpenIn { folder, project: None, alone: false });
            Ok(id)
        })
        .unwrap();
    let home = it.does(markdown(atlas)).unwrap().tab;
    for _ in 0..2 {
        it.desk.restart(crate::engine::testing::Ends::Killed);
        assert_eq!(it.location(split), (Side::Files, pane));
        assert_ne!(it.location(code).1, pane);
        assert_eq!(it.location(beside).0, Side::Main);
        assert_eq!(it.location(home).0, Side::Main);
        let model = it.desk.model();
        assert!(model[Sessions].layout(atlas).unwrap().tree(Side::Files).is_none());
        assert_eq!(model[Sessions].sight(session, sessions::Viewer::Window).unwrap().shows(pane), Some(split));
        assert_eq!(model[super::Viewer].pages.get(&split).unwrap().position.line, Positive::new(27));
    }
}

#[test]
fn background_open_in_an_empty_session_keeps_every_viewers_keyboard_visible() {
    for by in ["user", "agent", "plugin"] {
        let mut it = Machine::new();
        it.watch();
        let session = it.does(WorkspaceOpen { path: it.path("w/site") }).unwrap().session;
        it.does(ViewLeftTab { tab: LeftTab::Sessions, keep_layout: None }).unwrap();
        let mut browser = it.desk.browser();
        it.desk.watch(&mut browser, &[ViewName::Desk]);
        let open = FileOpen { session: Some(session), ..file("a.txt") };
        let tab = match by {
            "user" => it.does(FileOpen { background: Some(true), ..open }).unwrap().tab,
            _ => {
                let mut who = if by == "agent" { it.desk.agent(1, Level::Free) } else { it.desk.plugin("files", &[deckhand_protocol::plugin::PluginCapability::Focus]) };
                it.asks(&mut who, open).0.unwrap().tab
            }
        };
        it.desk.hears(&mut browser);
        it.desk.hears(&mut it.window);
        for who in [&it.window, &browser] {
            let desk = who.views.views().desk.as_ref().unwrap();
            assert_eq!((desk.left_tab, desk.session, desk.tab), (LeftTab::Sessions, Some(session), Some(tab)), "{by}");
        }
    }
}

#[test]
fn a_dirty_preview_stays_unless_the_user_decides_about_that_revision() {
    for fate in [None, Some(UnsavedFate::Discard), Some(UnsavedFate::Save)] {
        let mut it = Machine::new();
        it.watch();
        let tab = it.does(FileOpen { preview: Some(true), ..file("a.txt") }).unwrap().tab;
        let opened = it.read(tab);
        let doc = opened.doc;
        let changes = vec![DocChange { at: 0u32.into(), delete: 0u32.into(), insert: "edited ".into() }];
        let rev = it.does(DocEdit { doc, base_rev: opened.rev, changes, group: None }).unwrap().rev;
        if let Some(then) = fate {
            let unsaved = Some(vec![DocDecision { doc, rev: opened.rev, then }]);
            assert_eq!(it.does(FileOpen { preview: Some(true), unsaved, ..file("sub/b.txt") }).unwrap_err().code(), ErrorCode::UnsavedChanges);
            assert_eq!(it.active(), Some(tab));
        }
        let unsaved = fate.map(|then| vec![DocDecision { doc, rev, then }]);
        it.does(FileOpen { preview: Some(true), unsaved, ..file("sub/b.txt") }).unwrap();
        let tabs = &it.window.views.views().tabs.as_ref().unwrap().0;
        assert_eq!(tabs.get(&tab).map(|it| it.preview), fate.is_none().then_some(false));
        assert_eq!(fs::read_to_string(it.root.join("w/site/a.txt")).unwrap(), if fate == Some(UnsavedFate::Save) { "edited b\n" } else { "b\n" });
    }
}

#[test]
fn private_files_are_for_the_local_user_but_sign_ins_are_for_nobody() {
    let mut it = Machine::new();
    let mut agent = it.desk.agent(1, Level::Free);
    it.watch();
    for path in [".env", ".env.example", "id_test", "acp_token.json"] {
        fs::write(it.root.join("w/site").join(path), "example").unwrap();
        let reveal = FileTreeReveal { path: Some(FileArg::new(path).unwrap()), tab: None };
        assert_eq!(it.asks(&mut agent, file(path)).0.unwrap_err().code(), ErrorCode::CredentialsFile);
        if path == "acp_token.json" {
            assert_eq!(it.does(file(path)).unwrap_err().code(), ErrorCode::CredentialsFile);
            assert_eq!(it.does(reveal).unwrap_err().code(), ErrorCode::CredentialsFile);
        } else {
            it.does(file(path)).unwrap();
            it.does(reveal).unwrap();
        }
    }
    for path in [".claude/CLAUDE.md", ".pi/agent/AGENTS.md"] {
        let path = it.root.join(&HOME[1..]).join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "# Instructions").unwrap();
        let tab = it.does(WorkspaceOpen { path: FileArg::new(path.to_str().unwrap()).unwrap() }).unwrap().tab.unwrap();
        it.does(FileTreeReveal { tab: Some(tab), path: None }).unwrap();
    }
    for path in ["id_folder", "acp_token.json", &format!("{}/.claude", &HOME[1..])] {
        fs::create_dir_all(it.root.join(path)).unwrap();
        assert_eq!(it.does(WorkspaceOpen { path: it.path(path) }).unwrap_err().code(), ErrorCode::CredentialsFile);
    }
}

#[test]
fn the_guide_follows_headings_and_siblings_but_never_escapes_its_folder() {
    let mut it = Machine::new();
    let atlas = it.desk.model().engine.data().inside("atlas").unwrap();
    fs::create_dir_all(atlas.path()).unwrap();
    for name in ["GUIDE.md", "more.md", "../outside.md"] {
        fs::write(atlas.path().join(name), "# Help").unwrap();
    }
    let tab = it.does(DocOpenMarkdown { path: None, ..markdown(SessionId::here(1)) }).unwrap().tab;
    let follow = |url: &str| DocFollowLink { tab, url: WebAddress::new(url).unwrap() };
    assert_eq!(it.does(follow("#help")).unwrap().tab, Some(tab));
    assert_eq!(it.desk.model()[super::Viewer].pages.get(&tab).unwrap().position.anchor, Some(Heading::new("help").unwrap()));
    let more = it.does(follow("more.md#help")).unwrap().tab.unwrap();
    assert_ne!(more, tab);
    assert_eq!(it.does(DocFollowLink { tab: more, url: WebAddress::new("#help").unwrap() }).unwrap().tab, Some(more));
    assert_eq!(it.does(DocFollowLink { tab: more, url: WebAddress::new("GUIDE.md").unwrap() }).unwrap().tab, Some(tab));
    assert_eq!(it.does(DocFollowLink { tab: more, url: WebAddress::new("../outside.md").unwrap() }).unwrap_err().code(), ErrorCode::OutsideProject);
    assert_eq!(it.does(follow("../outside.md")).unwrap_err().code(), ErrorCode::OutsideProject);
}

#[test]
fn a_standalone_tree_is_the_windows_own_until_it_returns_to_a_project() {
    let mut it = Machine::new();
    it.session(3, "w/site", Some(it.site));
    let mut script = it.desk.program(crate::engine::testing::for_script());
    fs::create_dir(it.root.join("loose")).unwrap();
    it.watch();
    let loose = it.does(WorkspaceOpen { path: it.path("loose") }).unwrap().session;
    it.does(FileTreeFilter { text: Line::new("keep").unwrap() }).unwrap();
    let reveal = FileTreeReveal { path: Some(FileArg::new("sub/b.txt").unwrap()), tab: None };
    assert_eq!(it.asks(&mut script, reveal).0.unwrap_err().code(), ErrorCode::NotNow);
    it.desk.hears(&mut it.window);
    assert_eq!(it.window.views.views().file_tree.as_ref().unwrap().filter.as_str(), "keep");
    it.desk.restart(crate::engine::testing::Ends::Killed);
    it.window = it.desk.window();
    it.watch();
    assert_eq!(it.window.views.views().file_tree.as_ref().unwrap().root, it.path("loose"));
    it.does(SessionFocus { session: SessionId::here(3) }).unwrap();
    assert_eq!(it.window.views.views().file_tree.as_ref().unwrap().root, it.path("w/site"));
    it.does(SessionFocus { session: loose }).unwrap();
    assert_eq!(it.window.views.views().file_tree.as_ref().unwrap().root, it.path("loose"));
}

#[test]
fn a_workspace_open_outlives_the_session_that_happened_to_be_current() {
    let mut it = Machine::new();
    it.watch();
    fs::create_dir(it.root.join("loose")).unwrap();
    let current = it.does(WorkspaceOpen { path: it.path("w/site/a.txt") }).unwrap();
    let path = it.path("loose");
    it.desk.asks(&mut it.window, WorkspaceOpen { path });
    let mut other = it.desk.browser();
    it.desk.asks(&mut other, close(current.tab.unwrap()));
    assert_eq!(it.desk.answer(&mut other), Heard::Done);
    assert!(it.desk.model()[Sessions].session(current.session).is_err());
    it.works();
    assert_eq!(it.desk.heard(&mut it.window), [Heard::Pending, finished(Heard::Done)]);
    assert_eq!(it.window.views.views().file_tree.as_ref().unwrap().root, it.path("loose"));
}

#[test]
fn file_show_answers_a_panel_press_once_with_the_tab_it_opened() {
    use crate::{
        engine::testing::done,
        mail::proofs::{has_an_agent, integration},
    };
    use deckhand_protocol::{
        agent::IntegrationAbility,
        command::agents::{PanelAction, PanelSet},
    };
    use serde_json::json;
    let mut it = Machine::new();
    it.desk.does(|cx| _ = cx.new_id::<deckhand_protocol::id::Tab>());
    has_an_agent(&mut it.desk, 1);
    let mut link = integration(&mut it.desk, 1, &[IntegrationAbility::Panels]);
    it.watch();
    let panel: PanelSet = serde_json::from_value(json!({"panel":"files", "rows":[{"id":"one", "text":"File", "opens":true}]})).unwrap();
    it.asks(&mut link, panel).0.unwrap();
    it.desk.hears(&mut it.window);
    let TabShows::Agent(agent) = &it.window.views.views().tabs.as_ref().unwrap().0[&TabId::here(1)].shows else { panic!() };
    let rev = agent.panels.as_ref().unwrap()[0].rev;
    let action: PanelAction = serde_json::from_value(json!({"agent":"agt_1", "panel":"files", "rev":rev, "row":"one"})).unwrap();
    it.desk.asks(&mut it.window, action);
    let Some(CoreMessage::Call(call)) = it.desk.hears(&mut link).pop() else { panic!() };
    let CallWhat::Panel(panel) = call.what else { panic!() };
    let show = |path| FileShow { press: Some(panel.press), line: Some(Positive::new(7).unwrap()), ..shown(path) };
    let tab = it.asks(&mut link, show("a.txt")).0.unwrap().tab;
    assert_eq!(it.desk.model()[super::Viewer].pages.get(&tab).unwrap().position.line, Some(Positive::new(7).unwrap()));
    assert_eq!(it.asks(&mut link, show("sub/b.txt")).0.unwrap_err().code(), ErrorCode::Stale);
    it.desk.answers(&link, call.call, done());
    let Some(CoreMessage::Finished(result)) = it.desk.hears(&mut it.window).pop() else { panic!() };
    assert_eq!(result.answer.read::<PanelAction>().unwrap().tab, Some(tab));
    assert_eq!(it.asks(&mut link, show("a.txt")).0.unwrap_err().code(), ErrorCode::Stale);
    // A later background `FileShow` on the already-open tab does not jump the user's position.
    let second = it.asks(&mut link, FileShow { line: Some(Positive::new(99).unwrap()), ..shown("a.txt") }).0.unwrap().tab;
    assert_eq!(second, tab);
    assert_eq!(it.desk.model()[super::Viewer].pages.get(&tab).unwrap().position.line, Some(Positive::new(7).unwrap()));
    assert_eq!(it.desk.model()[super::Viewer].pages.iter().count(), 1);
}
