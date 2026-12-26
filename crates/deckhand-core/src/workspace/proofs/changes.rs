//! What git says, by the real one in a temporary folder with a home of its own: of a repository's checkouts, and of what is changed in one.
//! What a late or failing worker does to it is shown with answers that the test writes.

use std::{fs, path::PathBuf, time::Duration};

use deckhand_protocol::{
    command::{
        CommandArgs,
        desk::Done,
        files::{
            ChangeRow, ChangeScope, ChangedFile, ChangesCommit, ChangesDiscard, ChangesList, ChangesListReply, ChangesOpen, ChangesSelect, ChangesStage, ChangesUnstage, GitState, SelectedChange,
            Staged,
        },
    },
    id::ClientId,
    view::{DiffView, FileTreeView, ViewName},
};

use super::{super::Does, *};
use crate::engine::testing::{answers, disk::Steps, users_git};
use crate::workspace::Workspace;

/// The user's machine: `/w/site` is a repository and a project, and session 1 is there.
pub struct Machine {
    pub desk: Desk,
    window: Option<Someone>,
    pub root: PathBuf,
    _folder: tempfile::TempDir,
}
impl Machine {
    pub fn new(sets_up: impl FnOnce(&Self)) -> Self {
        Self::with_project("w/site", sets_up)
    }
    /// The project is this folder of the repository.
    pub fn with_project(project: &str, sets_up: impl FnOnce(&Self)) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        fs::create_dir_all(root.join(&HOME[1..])).unwrap();
        fs::create_dir_all(root.join("w/site")).unwrap();
        let home = root.join(&HOME[1..]);
        fs::write(
            home.join(".gitconfig"),
            "[user]\nname = t\nemail = t@example.invalid\n[commit]\ngpgsign = false\n[init]\ndefaultBranch = main\n[diff]\nnoprefix = true\ncontext = 0\n[core]\nquotePath = true\n",
        )
        .unwrap();
        let desk = Desk::on_this_machine(&root);
        let mut it = Self { desk, window: None, root, _folder: folder };
        it.is_there_again();
        it.git("w/site", &["init", "-q"]);
        sets_up(&it);
        it.project(project);
        it
    }
    /// A core that has just begun knows the user's shell, and has a window.
    pub fn is_there_again(&mut self) {
        let git = users_git(&self.root.join(&HOME[1..]), &std::env::var("PATH").unwrap(), &[]);
        self.desk.does(|cx| crate::launch::users_environment(cx, (**git.env()).clone()));
        self.window = Some(self.shows());
    }
    /// A window with the file panel open.
    fn shows(&mut self) -> Someone {
        let mut window = self.desk.window();
        self.desk.watch(&mut window, &[ViewName::Confirmations, ViewName::FileTree]);
        window
    }
    /// It is one, and so is a session's folder.
    pub fn project(&mut self, folder: &str) {
        let folder = self.at(folder);
        let mut window = self.window();
        adds(&mut self.desk, &mut window, folder.path().to_str().unwrap()).unwrap();
        self.window = Some(window);
        self.desk.does(|cx| {
            crate::sessions::put(cx, TabId::here(90), SessionId::here(1), "sh", None);
            super::super::works_in(cx, SessionId::here(1), Some(OpenIn { folder, project: None, alone: false }));
        });
        self.works();
    }
    pub fn at(&self, path: &str) -> Place {
        place(self.root.join(path).to_str().unwrap())
    }
    pub fn git(&self, folder: &str, args: &[&str]) -> String {
        super::real::git(&self.root.join(&HOME[1..]), &self.root.join(folder), args)
    }
    pub fn put(&self, path: &str, text: impl AsRef<[u8]>) {
        let path = self.root.join("w/site").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    pub fn commits(&self, message: &str) {
        self.git("w/site", &["add", "-A"]);
        self.git("w/site", &["commit", "-qm", message]);
    }
    /// Each of these files is committed, and is another one now.
    fn changes(&self, paths: &[&str]) {
        paths.iter().for_each(|path| self.put(path, "a\n"));
        self.commits("first");
        paths.iter().for_each(|path| self.put(path, "b\n"));
    }
    /// What stands for this folder, for whoever isn't here.
    fn handle(&mut self, page: &Someone, folder: &str) -> FileArg {
        let folder = self.at(folder);
        self.desk.does(|cx| cx.show_folder(&folder));
        let caller = self.desk.caller(page).unwrap();
        See { model: self.desk.model(), who: &caller, client: None }.file(&folder)
    }
    /// An agent in session 3, which is in this project's folder. It reaches no farther than its own session.
    fn confined(&mut self, folder: &str) -> Someone {
        let folder = self.at(folder);
        let (role, session) = (AgentRole::TabAgent, SessionId::here(3));
        let project = self.desk.model()[Workspace].projects.iter().find(|(_, it)| it.folder == folder).map(|(id, _)| *id);
        self.desk.does(|cx| {
            crate::sessions::put(cx, TabId::here(93), session, "sh", None);
            super::super::works_in(cx, session, Some(OpenIn { folder, project, alone: false }));
            let may = [PolicyChange::Control(PolicyControl { role, control: Control::Workspace }), PolicyChange::Reach(PolicyReach { role, reach: Reach::OwnSession })];
            is_on(cx, AgentId::here(2), project.unwrap(), Level::Strict, may);
        });
        self.desk.program(Token { session: Some(session), tab: Some(TabId::here(93)), ..for_agent(2) })
    }
    pub fn steps(&self) -> Steps {
        self.desk.there.0.borrow().machine.as_ref().unwrap().1.clone()
    }
    /// All that workers do now.
    pub fn works(&mut self) {
        for _ in 0..200 {
            let slot = self.desk.there.0.borrow().jobs.keys().next().copied();
            let Some(slot) = slot else { return };
            self.desk.works_in(slot, false);
        }
        panic!("it never ends");
    }
    /// What a command comes to. A question is agreed to if `agrees`, and else its words are the answer.
    pub fn asks<C: CommandArgs + Into<Command>>(&mut self, who: &mut Someone, command: C, agrees: bool) -> Result<C::Reply, Refusal> {
        self.desk.hears(who);
        self.desk.asks(who, command);
        let mut has_agreed = false;
        for _ in 0..20 {
            for message in self.desk.hears(who) {
                match message {
                    CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) if !has_agreed => return answer.read::<C>(),
                    CoreMessage::Finished(Finished { answer, .. }) => return answer.read::<C>(),
                    CoreMessage::Result(ResultMessage { result: Said::NeedsConfirmation(it), .. }) => {
                        if !agrees {
                            return Err(Refusal::new(ErrorCode::Declined, it.summary.as_str()));
                        }
                        self.desk.asks(who, ConfirmAccept { ask: it.ask, token: it.token.expect("they are the user") });
                        has_agreed = true;
                    }
                    _ => {}
                }
            }
            self.works();
            self.desk.later(Duration::from_millis(500));
        }
        panic!("no answer");
    }
    pub fn does<C: CommandArgs + Into<Command>>(&mut self, command: C) -> Result<C::Reply, Refusal> {
        let mut window = self.window();
        let did = self.asks(&mut window, command, true);
        self.window = Some(window);
        // (what is to be read again after it)
        self.settles();
        did
    }
    /// The window asks, and nobody has said yes.
    pub fn asks_only(&mut self, command: impl Into<Command>) {
        let mut window = self.window();
        self.desk.hears(&mut window);
        self.desk.asks(&mut window, command);
        self.window = Some(window);
    }
    /// To the only question that there is. What comes of it is only begun.
    fn agree(&mut self, window: &mut Someone) {
        let (ask, _, token) = self.desk.question(window).expect("it asks");
        self.desk.asks(window, ConfirmAccept { ask, token });
    }
    pub fn agrees(&mut self, command: impl Into<Command>) {
        self.asks_only(command);
        let mut window = self.window();
        self.agree(&mut window);
        self.window = Some(window);
    }
    pub fn says_yes(&mut self) -> Result<Done, Refusal> {
        let mut window = self.window();
        self.agree(&mut window);
        self.works();
        let said = self.desk.hears(&mut window);
        self.window = Some(window);
        let finished = said.into_iter().find_map(|message| if let CoreMessage::Finished(Finished { answer, .. }) = message { Some(answer) } else { None });
        finished.expect("it is over").read::<ChangesDiscard>()
    }
    fn window(&mut self) -> Someone {
        self.window.take().unwrap_or_else(|| self.shows())
    }
    fn settles(&mut self) {
        self.works();
        self.desk.later(Duration::from_secs(2));
        self.works();
    }
    /// A Changes tab of session 1, for its folder or for this path.
    pub fn opens(&mut self, path: Option<&str>) -> TabId {
        let path = path.map(|path| arg(self.root.join(path).to_str().unwrap()));
        self.does(ChangesOpen { session: Some(SessionId::here(1)), path }).unwrap().tab
    }
    pub fn list(&mut self, tab: TabId) -> ChangesListReply {
        self.settles();
        self.does(ChangesList { tab: Some(tab), path: None }).unwrap()
    }
    pub fn rows(&mut self, tab: TabId) -> Vec<String> {
        self.list(tab).files.iter().map(told).collect()
    }
    /// The view of whoever has a tree of this folder.
    fn view(&self, who: &Someone, root: &FileArg) -> FileTreeView {
        let caller = self.desk.caller(who).unwrap();
        let see = See { model: self.desk.model(), who: &caller, client: Some(ClientId(who.run)) };
        let mut view = serde_json::from_value(serde_json::json!({
            "root": root, "checkouts": [], "expanded": [], "hide_ignored": false, "filter": "", "page": 0, "tree": { "rows": [], "pages": 1, "loading": false }, "changes": [], "loading": false, "outline": []
        }))
        .unwrap();
        super::super::changes::in_file_tree(&see, &mut view);
        view
    }
    /// The view's part of it, for this one, or for the window.
    pub fn sees(&mut self, who: Option<&Someone>) -> (Vec<String>, Option<SelectedChange>, DiffView) {
        let mut window = None;
        if who.is_none() {
            window = Some(self.window());
        }
        let it = who.or(window.as_ref()).unwrap();
        let view = self.view(it, &FileArg::new("/").unwrap());
        if window.is_some() {
            self.window = window;
        }
        (view.changes.iter().map(told).collect(), view.selected, view.diff.unwrap_or(DiffView { text: String::new(), loading: false, note: None }))
    }
    /// Its text, once the window has chosen it.
    pub fn diff(&mut self, tab: TabId, file: &ChangedFile, staged: bool) -> String {
        let change = SelectedChange { file: file.clone(), scope: ChangeScope::Uncommitted, staged };
        self.does(ChangesSelect { tab, change }).unwrap();
        self.sees(None).2.text
    }
}
fn names(files: &[ChangeRow]) -> Vec<&str> {
    files.iter().map(|it| it.file.path.as_str()).collect()
}
pub fn is(path: &str, state: GitState) -> ChangedFile {
    ChangedFile { path: path.into(), state }
}
fn told(it: &ChangeRow) -> String {
    let number = |sign, it: Option<deckhand_protocol::number::Count>| it.map_or(String::new(), |it| format!(" {sign}{}", it.get()));
    let staged = match it.staged {
        Staged::None => "",
        Staged::Partly => " staged in part",
        Staged::All => " staged",
    };
    let from = it.from.as_ref().map_or(String::new(), |from| format!(" from {from}"));
    let more = [(it.scope == ChangeScope::Committed, " committed"), (it.binary, " binary"), (it.credential, " secret")];
    let more: String = more.iter().filter(|(is, _)| *is).map(|(_, word)| *word).collect();
    format!("{:?} {}{from}{staged}{}{}{more}", it.file.state, it.file.path, number('+', it.added), number('-', it.removed))
}
/// `one`, `two`, … each on a line of its own, and these in other words.
pub fn lines(changed: &[(usize, &str)]) -> String {
    (1..=20).map(|n| changed.iter().find(|(at, _)| *at == n).map_or(format!("line {n}\n"), |(_, text)| format!("{text}\n"))).collect()
}

/// T16 and T17 of P1's review, and what else v1's `wt_scan_lists_checkouts_and_branches` had from git.
#[test]
fn git_says_the_branch_the_commit_and_the_bare_repository_of_each_checkout() {
    let mut it = Machine::new(|it| {
        it.put("a.txt", "a\n");
        it.commits("first");
        it.git("w", &["clone", "-q", "--bare", "site", "store.git"]);
        it.git("w/store.git", &["worktree", "add", "-q", "-b", "topic", "../linked", "main"]);
        it.git("w/store.git", &["branch", "behind", "main"]);
        fs::write(it.root.join("w/linked/b.txt"), "b\n").unwrap();
        it.git("w/linked", &["add", "."]);
        it.git("w/linked", &["commit", "-qm", "second"]);
        fs::write(it.root.join("w/linked/new.txt"), "new\n").unwrap();
    });
    it.project("w/linked");
    let head = it.git("w/linked", &["rev-parse", "HEAD"]);
    let path = arg(it.root.join("w/linked").to_str().unwrap());
    let reply = it.does(WorktreeList { path: Some(path) }).unwrap();
    assert_eq!((reply.default_branch.as_ref().map(Line::as_str), &reply.problem), (Some("main"), &None));
    let row = |name: &str| reply.worktrees.iter().find(|row| row.path.as_str().ends_with(name)).unwrap_or_else(|| panic!("{name}: {:?}", reply.worktrees));
    let (main, linked) = (row("store.git"), row("linked"));
    assert!(main.main && main.git.as_ref().unwrap().bare && main.work.is_none(), "{main:?}");
    let git = linked.git.as_ref().unwrap();
    assert_eq!((git.branch.as_ref().map(Line::as_str), git.commit.as_ref().map(Line::as_str)), (Some("topic"), Some(head.trim())));
    let work = linked.work.as_ref().unwrap();
    assert_eq!((work.changed.get(), work.merged, work.ahead.map(|it| it.get()), work.behind.map(|it| it.get())), (1, false, Some(1), Some(0)));
    let behind = reply.branches.iter().find(|it| it.name.as_str() == "behind").unwrap();
    assert_eq!((behind.merged, behind.subject.as_ref().map(Line::as_str)), (Some(true), Some("first")));
}

/// v1's `changes_scan…` and `committed…` tests: every kind of change, by names that git writes in quotes, with a user's settings that
/// change how it tells a diff.
#[test]
fn a_list_has_every_change_and_the_view_has_the_chosen_one() {
    let odd = "ü \"q\"\tname.txt";
    let mut it = Machine::new(|it| {
        for (path, text) in [
            ("edit.txt", lines(&[])),
            ("part.txt", lines(&[])),
            ("gone.txt", "gone\n".into()),
            ("old.txt", lines(&[(1, "of the renamed")])),
            (odd, "a\n".into()),
            (".env", "KEY=hunter2hunter2\n".into()),
        ] {
            it.put(path, text);
        }
        it.put("bin", b"\0\x01");
        it.commits("first");
        it.git("w/site", &["switch", "-qc", "topic"]);
        it.put("committed.txt", "one\ntwo\n");
        it.commits("second");
        it.put("part.txt", lines(&[(2, "TWO")]));
        fs::rename(it.root.join("w/site/old.txt"), it.root.join("w/site/new name.txt")).unwrap();
        it.put("added.txt", "added\n");
        it.git("w/site", &["add", "-A"]);
        it.put("part.txt", lines(&[(2, "TWO"), (18, "EIGHTEEN")]));
        it.put("edit.txt", lines(&[(5, "FIVE")]));
        fs::remove_file(it.root.join("w/site/gone.txt")).unwrap();
        it.put(odd, "a\nb\n");
        it.put("bin", b"\0\x02\x03");
        it.put(".env", "KEY=other0other0\n");
        it.put("deep/untracked.txt", "1\n2\n3");
    });
    let tab = it.opens(None);
    let odd_row = format!("Modified {odd} +1 -0");
    let all = [
        "Modified .env +1 -1 secret",
        "Modified bin binary",
        "Modified edit.txt +1 -1",
        "Modified part.txt staged in part +2 -2",
        &odd_row,
        "Added added.txt staged +1 -0",
        "Deleted gone.txt +0 -1",
        "Renamed new name.txt from old.txt staged +0 -0",
        "Untracked deep/untracked.txt +3 -0",
        "Added committed.txt +2 -0 committed",
    ];
    let list = it.list(tab);
    assert_eq!(list.files.iter().map(told).collect::<Vec<_>>(), all);
    assert_eq!((list.branch.unwrap().as_str(), list.default_branch.unwrap().as_str(), list.ahead.unwrap().get(), list.problem, list.truncated), ("topic", "main", 1, None, false));
    // Another way to the same checkout is the same tab, and a file that is named is the one that is chosen
    assert_eq!(it.opens(Some("w/site/deep/untracked.txt")), tab);
    let (rows, selected, diff) = it.sees(None);
    assert_eq!((rows.len(), selected.unwrap().file, diff.text.as_str(), diff.loading), (10, is("deep/untracked.txt", GitState::Untracked), "@@ -0,0 +1,3 @@ new file\n+1\n+2\n+3\n", false));
    for (file, staged, has, hasnt) in [("part.txt", true, "+TWO", "EIGHTEEN"), ("part.txt", false, "+EIGHTEEN", "+TWO"), (odd, false, "+b", "+++")] {
        let text = it.diff(tab, &is(file, GitState::Modified), staged);
        assert!(text.starts_with("@@ ") && text.contains(has) && !text.contains(hasnt), "{file}: {text}");
    }
    for (file, note) in [(".env", "key or a password"), ("bin", "binary")] {
        assert_eq!(it.diff(tab, &is(file, GitState::Modified), false), "");
        let note_is = it.sees(None).2.note.unwrap();
        assert!(note_is.as_str().contains(note), "{note_is:?}");
    }

    // A browser has a choice of its own, isn't told that there is a secret, and can't choose that: then all stays as it was.
    let mut page = it.desk.browser();
    let choice = |path: &str| ChangesSelect { tab, change: SelectedChange { file: is(path, GitState::Modified), scope: ChangeScope::Uncommitted, staged: false } };
    it.asks(&mut page, choice("edit.txt"), false).unwrap();
    assert_eq!(it.asks(&mut page, choice(".env"), false).unwrap_err().code(), ErrorCode::Stale);
    it.settles();
    let (rows, selected, diff) = it.sees(Some(&page));
    assert_eq!((rows.len(), selected.unwrap().file.path.as_str()), (9, "edit.txt"));
    assert!(diff.text.contains("+FIVE"));
    assert_eq!(it.sees(None).1.unwrap().file.path, "bin");
    let listed = it.asks(&mut page, ChangesList { tab: Some(tab), path: None }, false).unwrap();
    assert!(!listed.root.as_str().starts_with(it.root.to_str().unwrap()), "{:?}", listed.root);

    // What is chosen goes, and the next one is chosen
    it.git("w/site", &["checkout", "-q", "--", "bin"]);
    it.list(tab);
    assert_eq!(it.sees(None).1.unwrap().file.path, ".env");
}

/// An answer counts only for what is looked at now, and what can't be read is told, beside what was known.
#[test]
fn what_comes_late_or_not_at_all_is_never_shown_as_what_is_there() {
    let mut it = Machine::new(|it| {
        it.put("a.txt", "a\n");
        it.put("b.txt", "b\n");
        it.commits("first");
        it.put("a.txt", "AAA\n");
        it.put("b.txt", "BBB\n");
    });
    let tab = it.opens(None);
    let mut window = it.window();
    let choice = |path: &str| ChangesSelect { tab, change: SelectedChange { file: is(path, GitState::Modified), scope: ChangeScope::Uncommitted, staged: false } };
    it.desk.asks(&mut window, choice("b.txt"));
    let first = *it.desk.there.0.borrow().jobs.keys().next().unwrap();
    assert_eq!(it.sees(Some(&window)).2, DiffView { text: String::new(), loading: true, note: None });
    it.desk.asks(&mut window, choice("a.txt"));
    if it.desk.there.0.borrow().jobs.contains_key(&first) {
        it.desk.works_in(first, true);
    }
    assert_eq!(it.sees(Some(&window)).2.text, "");
    it.works();
    assert!(it.sees(Some(&window)).2.text.contains("+AAA"));
    it.window = Some(window);

    // Git says nothing any more
    fs::rename(it.root.join("w/site/.git/objects"), it.root.join("w/objects")).unwrap();
    let list = it.list(tab);
    assert!(list.files.len() == 2 && list.problem.is_some(), "{list:?}");
    fs::rename(it.root.join("w/objects"), it.root.join("w/site/.git/objects")).unwrap();
    assert_eq!(it.list(tab).problem, None);
    // Where nothing was known there is no list
    fs::create_dir(it.root.join("w/plain")).unwrap();
    it.project("w/plain");
    assert_eq!(it.does(ChangesOpen { session: Some(SessionId::here(1)), path: None }).unwrap_err().code(), ErrorCode::NotFound);
}

// ---- what the user does with it

fn stage(tab: TabId, file: &str, state: GitState) -> ChangesStage {
    ChangesStage { tab, file: is(file, state), hunk: None }
}
fn unstage(tab: TabId, file: &str, state: GitState) -> ChangesUnstage {
    ChangesUnstage { tab, file: is(file, state), hunk: None }
}
fn hunk_of(text: &str, with: &str) -> Line {
    let mut head = "";
    for line in text.lines() {
        if line.starts_with("@@ ") {
            head = line;
        }
        if line.contains(with) {
            return Line::cleaned(head);
        }
    }
    panic!("{with} isn't in {text}");
}

/// v1's `changes_stage…`: a whole file of each kind goes into the index and out of it again, and nothing else of the index changes.
#[test]
fn staging_and_unstaging_take_all_of_one_file_and_nothing_else() {
    for has_commit in [true, false] {
        let mut it = Machine::new(|it| {
            if has_commit {
                for path in ["edit.txt", "gone.txt", "old.txt", "was-a-file"] {
                    it.put(path, lines(&[(1, path)]));
                }
                it.commits("first");
                it.put("edit.txt", "other\n");
                fs::remove_file(it.root.join("w/site/gone.txt")).unwrap();
                fs::remove_file(it.root.join("w/site/was-a-file")).unwrap();
                it.put("was-a-file/in it.txt", "in a folder\n");
            }
            it.put("new *.txt", "new\n");
            it.put("new b.txt", "also\n");
            it.put("staged.txt", "staged\n");
            it.git("w/site", &["add", "staged.txt"]);
        });
        let tab = it.opens(None);
        let index = |it: &Machine| it.git("w/site", &["ls-files", "--stage"]);
        let before = index(&it);
        let mut all = vec![("new *.txt", GitState::Untracked)];
        if has_commit {
            all.extend([("edit.txt", GitState::Modified), ("gone.txt", GitState::Deleted), ("was-a-file", GitState::Deleted)]);
        }
        for (path, state) in all {
            let now = if state == GitState::Untracked { GitState::Added } else { state };
            assert_eq!(it.does(unstage(tab, path, state)).unwrap_err().code(), ErrorCode::AlreadyDone);
            it.does(stage(tab, path, state)).unwrap();
            let rows = it.rows(tab);
            assert!(rows.iter().any(|row| row.starts_with(&format!("{now:?} {path} staged"))), "{path}: {rows:?}");
            assert_eq!(it.git("w/site", &["diff", "--cached", "--name-only", "--no-renames"]).lines().count(), 2, "{path}");
            assert_eq!(it.does(stage(tab, path, now)).unwrap_err().code(), ErrorCode::AlreadyDone);
            it.does(unstage(tab, path, now)).unwrap();
            assert_eq!(index(&it), before, "{path}");
        }
        if has_commit {
            // only the new name of one that was renamed is staged, since at the old one there can be another file. Both come out again
            it.git("w/site", &["mv", "old.txt", "renamed.txt"]);
            it.put("renamed.txt", lines(&[(1, "old.txt"), (9, "edited")]));
            it.put("old.txt", "another file\n");
            it.list(tab);
            it.does(stage(tab, "renamed.txt", GitState::Renamed)).unwrap();
            assert_eq!(it.git("w/site", &["status", "--porcelain", "old.txt", "renamed.txt"]), "R  old.txt -> renamed.txt\n?? old.txt\n");
            it.list(tab);
            it.does(unstage(tab, "renamed.txt", GitState::Renamed)).unwrap();
            assert_eq!(index(&it), before);
        }
        assert_eq!(it.does(stage(tab, "nothing.txt", GitState::Modified)).unwrap_err().code(), ErrorCode::Stale);
    }
}

/// v1's cases of `diff_view_test`: one hunk goes into the index and comes out again, in a file whose name git writes in quotes; and what
/// isn't as it was shown is refused, also if its `@@` line is the same.
#[test]
fn a_part_of_a_file_is_staged_only_as_it_was_shown() {
    for path in ["a.txt", "deep/ü \"q\"\t\\ name.txt"] {
        let mut it = Machine::new(|it| {
            it.put(path, lines(&[]).trim_end());
            it.put("old.txt", lines(&[(1, "of the renamed")]));
            it.put("empty.txt", "");
            it.commits("first");
            it.put(path, lines(&[(2, "TWO"), (20, "TWENTY")]).trim_end());
            it.git("w/site", &["mv", "old.txt", "renamed.txt"]);
            it.put("renamed.txt", lines(&[(1, "of the renamed"), (3, "THREE"), (15, "FIFTEEN")]));
            it.git("w/site", &["add", "renamed.txt"]);
            it.put("empty.txt", "text\n");
        });
        let tab = it.opens(None);
        let cached = |it: &Machine, path: &str| it.git("w/site", &["-c", "diff.noprefix=false", "diff", "--cached", "-U0", "--", path]);
        let part = |path: &str, state, hunk: &Line| (ChangesStage { tab, file: is(path, state), hunk: Some(hunk.clone()) }, ChangesUnstage { tab, file: is(path, state), hunk: Some(hunk.clone()) });
        let file = is(path, GitState::Modified);

        let text = it.diff(tab, &file, false);
        let (two, twenty) = (hunk_of(&text, "+TWO"), hunk_of(&text, "+TWENTY"));
        it.does(part(path, GitState::Modified, &twenty).0).unwrap();
        assert!(cached(&it, path).contains("+TWENTY") && !cached(&it, path).contains("+TWO\n"));
        let text = it.diff(tab, &file, true);
        assert!(text.contains("+TWENTY") && !text.contains("+TWO\n"), "{text}");
        it.does(part(path, GitState::Modified, &hunk_of(&text, "+TWENTY")).1).unwrap();
        assert_eq!(cached(&it, path), "");

        // Of the user's file nothing changes, and what changed since it was shown isn't staged
        it.diff(tab, &file, false);
        let other = lines(&[(2, "OTHER"), (20, "TWENTY")]);
        it.put(path, other.trim_end());
        assert_eq!(it.does(part(path, GitState::Modified, &two).0).unwrap_err().code(), ErrorCode::Stale);
        assert_eq!(cached(&it, path), "");
        assert_eq!(fs::read_to_string(it.root.join("w/site").join(path)).unwrap(), other.trim_end());

        // Of one that was renamed the name stays staged
        let text = it.diff(tab, &is("renamed.txt", GitState::Renamed), true);
        it.does(part("renamed.txt", GitState::Renamed, &hunk_of(&text, "+THREE")).1).unwrap();
        let left = it.git("w/site", &["diff", "--cached", "-M", "-U0", "--", "old.txt", "renamed.txt"]);
        assert!(left.contains("rename to renamed.txt") && left.contains("+FIFTEEN") && !left.contains("+THREE"), "{left}");
        // One that was empty
        let text = it.diff(tab, &is("empty.txt", GitState::Modified), false);
        it.does(part("empty.txt", GitState::Modified, &hunk_of(&text, "+text")).0).unwrap();
        assert!(cached(&it, "empty.txt").contains("+text"));
    }
}

/// v1's `changes_commit…`: hooks run as in a terminal, and what they refuse isn't committed. Meanwhile nothing else is done there, in
/// whichever tab, and it is done also if whoever asked has gone.
#[test]
fn one_thing_is_done_at_a_time_and_a_commit_runs_the_users_hooks() {
    let mut it = Machine::new(|it| {
        it.put("a.txt", "a\n");
        it.commits("first");
        it.put("a.txt", "AAA\n");
        it.put("b.txt", "b\n");
        let hook = it.root.join("w/site/.git/hooks/commit-msg");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, "#!/bin/sh\ngrep -q good \"$1\" || { echo 'the hook says no' >&2; exit 1; }\n").unwrap();
        // (a program of the user's own, by the `PATH` of their shell)
        let (first, tool) = (hook.with_file_name("pre-commit"), it.root.join("bin/users-linter"));
        fs::create_dir(tool.parent().unwrap()).unwrap();
        fs::write(&first, "#!/bin/sh\nexec users-linter\n").unwrap();
        fs::write(&tool, format!("#!/bin/sh\necho linted >> '{}'\n", it.root.join("linted").display())).unwrap();
        for file in [&hook, &first, &tool] {
            fs::set_permissions(file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
    });
    let path = format!("{}:{}", it.root.join("bin").display(), std::env::var("PATH").unwrap());
    let git = users_git(&it.root.join(&HOME[1..]), &path, &[]);
    it.desk.does(|cx| crate::launch::users_environment(cx, (**git.env()).clone()));
    let tab = it.opens(None);
    let commit = |message: &str| ChangesCommit { tab, message: deckhand_protocol::text::Text::new(message).unwrap() };
    assert_eq!(it.does(commit("good")).unwrap_err().code(), ErrorCode::NotNow);

    let mut page = it.desk.browser();
    let mut window = it.window();
    it.desk.asks(&mut window, stage(tab, "a.txt", GitState::Modified));
    it.desk.hangs_up(&window);
    it.desk.hears(&mut page);
    it.desk.asks(&mut page, stage(tab, "b.txt", GitState::Untracked));
    assert_eq!(it.desk.answer(&mut page), Heard::Refused(ErrorCode::Busy));
    it.settles();
    assert_eq!(it.rows(tab), ["Modified a.txt staged +1 -1", "Untracked b.txt +1 -0"]);

    let head = |it: &Machine| it.git("w/site", &["log", "-1", "--format=%s"]);
    let refused = it.does(commit("bad")).unwrap_err();
    assert!(refused.code() == ErrorCode::ProgramFailed && refused.message().contains("the hook says no"), "{refused:?}");
    assert_eq!((head(&it).trim(), it.does(commit("  \n")).unwrap_err().code()), ("first", ErrorCode::BadArguments));
    it.does(commit("good\n\nwith more")).unwrap();
    assert_eq!((head(&it).trim(), it.rows(tab)), ("good", vec!["Untracked b.txt +1 -0".to_string()]));
    assert_eq!(fs::read_to_string(it.root.join("linted")).unwrap(), "linted\nlinted\n");
}
/// v1's `changes_commit_timeout…`, and what a hook said, which is cut at any place, also in the middle of a password. (That the hooks end with it, and that the lock stays, is in `deckhand-files`.)
#[test]
fn a_commit_that_was_ended_says_what_is_there_now() {
    use crate::engine::io::git::{Committed, Did, End, Head, Ran};
    let lock = || Some(place("/w/site/.git/index.lock"));
    let says = |head, end| {
        let did = Did { ran: answers::ran(end, "running the tests\n"), left: lock() };
        super::super::stage::came_of(Committed { head, did }).map_err(|why| (why.code(), why.message().to_owned()))
    };
    assert_eq!(says(Head::New("c".into()), End::Code(0)), Ok(()));
    let (_, words) = says(Head::New("c".into()), End::TimeUp).unwrap_err();
    assert!(words.contains("The commit is made") && words.contains("took too long"), "{words}");
    let (code, words) = says(Head::AsBefore, End::TimeUp).unwrap_err();
    assert!(code == ErrorCode::Timeout && words.contains("Nothing was committed") && words.contains("running the tests") && words.contains("index.lock"), "{words}");
    let codes = [End::Code(0), End::TimeUp, End::Stopped, End::Signal(15)].map(|end| says(Head::AsBefore, end).unwrap_err().0);
    assert_eq!(codes, [ErrorCode::ProgramFailed, ErrorCode::Timeout, ErrorCode::Cancelled, ErrorCode::Interrupted]);
    // (three lines are told, so without the cut the first would be, too)
    let tail = concat!("TOKEN_PART_AFTER_CUT_", "9876543210abcdef");
    let ran = Ran { end: End::Code(1), said: format!("{tail}\nafter\nhook refused\n").into_bytes(), cut: true };
    let why = super::super::stage::came_of(Committed { head: Head::AsBefore, did: Did { ran, left: None } }).unwrap_err();
    assert!(!why.message().contains(tail) && why.message().contains("hook refused"), "{why:?}");
}

/// What is easily taken for something else: a name that is in the list twice, a secret under a new name, a program that was deleted, a
/// repository in this one.
#[test]
fn a_change_is_known_by_what_it_is_and_not_by_its_name_alone() {
    let mut it = Machine::new(|it| {
        it.put(".env.prod", "PROD=hunter2hunter2\n");
        it.put(".env", "KEY=hunter2hunter2\n");
        it.put("Library/Keychains/notes.txt", "the third shelf\n"); // (only its folder says that this is a secret)
        it.put("run.sh", "#!/bin/sh\n");
        it.put("twice.txt", "committed\n");
        fs::set_permissions(it.root.join("w/site/run.sh"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        it.commits("first");
        it.git("w/site", &["switch", "-qc", "topic"]);
        it.git("w/site", &["mv", ".env.prod", "plain prod.txt"]);
        it.commits("renamed");
        it.git("w/site", &["mv", ".env", "plain.txt"]);
        it.git("w/site", &["mv", "Library/Keychains/notes.txt", "plain notes.txt"]);
        it.git("w/site", &["rm", "-q", "run.sh"]);
        it.git("w/site", &["rm", "-q", "--cached", "twice.txt"]);
        it.put("twice.txt", "mine\n");
        it.put("inner/x.txt", "x\n");
        it.git("w/site/inner", &["init", "-q"]);
    });
    let tab = it.opens(None);
    let all = [
        "Deleted run.sh staged +0 -1",
        "Deleted twice.txt staged +0 -1",
        "Renamed plain notes.txt from Library/Keychains/notes.txt staged +0 -0 secret",
        "Renamed plain.txt from .env staged +0 -0 secret",
        "Untracked inner/",
        "Untracked twice.txt +1 -0",
        "Renamed plain prod.txt from .env.prod +0 -0 committed secret",
    ];
    assert_eq!(it.rows(tab), all);
    // Whoever isn't here isn't told that there is a secret, by either name
    let mut page = it.desk.browser();
    let list = it.asks(&mut page, ChangesList { tab: Some(tab), path: None }, true).unwrap();
    assert_eq!(names(&list.files), ["run.sh", "twice.txt", "inner/", "twice.txt"]);
    for (scope, path) in [(ChangeScope::Uncommitted, "plain.txt"), (ChangeScope::Uncommitted, "plain notes.txt"), (ChangeScope::Committed, "plain prod.txt")] {
        it.does(ChangesSelect { tab, change: SelectedChange { file: is(path, GitState::Renamed), scope, staged: false } }).unwrap();
        let DiffView { text, note, .. } = it.sees(None).2;
        assert!(text.is_empty() && note.unwrap().as_str().contains("a key or a password"), "{path}");
    }
    let discard = |path: &str, state| ChangesDiscard { tab, file: is(path, state), trash: Some(true) };
    assert_eq!(it.does(discard("inner/", GitState::Untracked)).unwrap_err().code(), ErrorCode::NotNow);
    // The deleted one can't come back over the new one, so that goes first
    assert_eq!(it.does(discard("twice.txt", GitState::Deleted)).unwrap_err().code(), ErrorCode::AlreadyExists);
    it.does(discard("twice.txt", GitState::Untracked)).unwrap();
    it.does(discard("twice.txt", GitState::Deleted)).unwrap();
    assert_eq!(fs::read_to_string(it.root.join("w/site/twice.txt")).unwrap(), "committed\n");
    // A hunk of a file that is gone is all of it, and it comes back as the program that it was
    let text = it.diff(tab, &is("run.sh", GitState::Deleted), true);
    it.does(ChangesUnstage { hunk: Some(hunk_of(&text, "-#!/bin/sh")), ..unstage(tab, "run.sh", GitState::Deleted) }).unwrap();
    assert!(it.git("w/site", &["ls-files", "--stage", "run.sh"]).starts_with("100755"));
}

/// v1's `changes_refresh_is_debounced`: of many changes on the disk one look comes, and none if nobody has it in front of them.
#[test]
fn what_changes_on_the_disk_is_read_once_and_only_for_whoever_looks() {
    let mut it = Machine::new(|it| {
        it.put("a.txt", "a\n");
        it.commits("first");
    });
    let tab = it.opens(None);
    it.settles();
    it.put("a.txt", "b\n");
    let at = it.at("w/site/a.txt");
    let reads = |it: &mut Machine| {
        let mut times = 0;
        for _ in 0..30 {
            it.desk.does(|cx| super::super::changed(cx, &at));
            it.desk.later(Duration::from_millis(100));
            times += usize::from(it.desk.is_at_work("changes") || it.desk.is_at_work("Reads"));
            it.works();
        }
        it.settles();
        times
    };
    let times = reads(&mut it);
    assert!((1..=4).contains(&times), "{times} (3 s, at most one look in 1.5 s, each with a diff)");
    assert_eq!(it.sees(None).0, ["Modified a.txt +1 -1"]);
    // (what the core really has watched, not what the changes would like)
    let watched = |it: &Machine| it.desk.there.0.borrow().watched.iter().cloned().collect::<Vec<_>>();
    assert_eq!(watched(&it), [it.at("w/site"), it.at("w/site/.git")]);
    // With the panel closed nothing is read, and once it is open again all is as it is then
    let mut window = it.window();
    it.desk.watch(&mut window, &[ViewName::Confirmations]);
    it.window = Some(window);
    it.put("a.txt", "b\nc\n");
    assert_eq!((reads(&mut it), watched(&it)), (0, vec![]));
    let mut window = it.window();
    it.desk.watch(&mut window, &[ViewName::Confirmations, ViewName::FileTree]);
    it.window = Some(window);
    it.settles();
    assert_eq!(it.sees(None).0, ["Modified a.txt +2 -1"]);
    // Whoever is gone for good looks at nothing, nor does whoever closed the tab
    let window = it.window();
    it.desk.is_needed();
    it.desk.hangs_up(&window);
    it.desk.later(Duration::from_secs(2 * 60 * 60));
    assert_eq!((reads(&mut it), it.desk.model()[Workspace].chosen.len()), (0, 0));
    assert_eq!(it.opens(None), tab);
    assert_ne!(reads(&mut it), 0);
    it.does(deckhand_protocol::command::desk::TabClose { tab, comments: None, unsaved: None }).unwrap();
    assert_eq!(reads(&mut it), 0);
    it.put("a.txt", "a\n");
    let tab = it.opens(None);
    assert_eq!(it.rows(tab), Vec::<String>::new());
}

/// Of random texts, with Windows line ends and without an end of the last line: each hunk of a file goes into the index and comes out
/// again, in any order. Then the index is as it was, and the file never changed.
#[test]
fn hunks_go_into_the_index_and_out_again_in_any_order() {
    use proptest::{collection::vec, prelude::*, test_runner::TestRunner};
    let mut it = Machine::new(|it| {
        it.put("a.txt", "a\n");
        it.commits("first");
        it.put("b.txt", "untouched\n");
    });
    let tab = it.opens(None);
    // (each line of 30: 0 to 7 leave it, and the others drop it, change it, or put one before it)
    let texts = (vec(0..11u8, 30), any::<bool>(), any::<bool>(), vec(any::<prop::sample::Index>(), 24));
    let (it, parts) = (std::cell::RefCell::new(it), std::cell::Cell::new(0));
    let config = ProptestConfig { cases: 12, failure_persistence: None, ..ProptestConfig::default() };
    let ran = TestRunner::new(config).run(&texts, |(changes, windows, ends, picks)| {
        let it = &mut *it.borrow_mut();
        let end = if windows { "\r\n" } else { "\n" };
        let text = |lines: Vec<String>| lines.join(end) + if ends { end } else { "" };
        let new = changes.iter().enumerate().flat_map(|(n, how)| match how {
            8 => vec![],
            9 => vec![format!("other {n}")],
            10 => vec!["one more".into(), format!("line {n}")],
            _ => vec![format!("line {n}")],
        });
        it.put("a.txt", text((0..30).map(|n| format!("line {n}")).collect()));
        it.git("w/site", &["add", "a.txt"]);
        it.git("w/site", &["commit", "-qm", "next", "--allow-empty"]);
        let new = text(new.collect());
        it.put("a.txt", &new);
        let before = it.git("w/site", &["ls-files", "--stage"]);
        let mut pick = picks.into_iter();
        for does in [Does::Stage, Does::Unstage] {
            for _ in 0..12 {
                it.list(tab);
                let list = it.list(tab);
                let staged = |row: &&ChangeRow| row.file.path == "a.txt" && row.staged != if does == Does::Stage { Staged::All } else { Staged::None };
                let Some(row) = list.files.iter().find(staged) else { break };
                let shown = it.diff(tab, &row.file, does == Does::Unstage);
                let heads: Vec<_> = shown.lines().filter(|line| line.starts_with("@@ ")).map(Line::cleaned).collect();
                let (file, hunk) = (row.file.clone(), Some(pick.next().unwrap().get(&heads).clone()));
                match does {
                    Does::Stage => it.does(ChangesStage { tab, file, hunk }).unwrap(),
                    Does::Unstage => it.does(ChangesUnstage { tab, file, hunk }).unwrap(),
                };
                parts.set(parts.get() + 1);
            }
            let staged = it.git("w/site", &["-c", "core.autocrlf=false", "show", ":a.txt"]);
            let want = if does == Does::Stage { new.clone() } else { text((0..30).map(|n| format!("line {n}")).collect()) };
            prop_assert_eq!(staged, want);
        }
        prop_assert_eq!(it.git("w/site", &["ls-files", "--stage"]), before);
        prop_assert_eq!(fs::read_to_string(it.root.join("w/site/a.txt")).unwrap(), new);
        Ok(())
    });
    ran.unwrap();
    // (some 48 on the average, and by chance as few as 30)
    assert!(parts.get() > 15, "{parts:?}");
}

/// What is changed in a submodule is told, and only there can it be staged. The commit that it is at is staged here.
#[test]
fn a_submodule_is_a_change_of_its_own() {
    let mut it = Machine::new(|it| {
        fs::create_dir(it.root.join("w/inner")).unwrap();
        it.git("w/inner", &["init", "-q"]);
        it.git("w/inner", &["commit", "-qm", "inner", "--allow-empty"]);
        it.git("w/site", &["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", "../inner", "sub"]);
        it.commits("first");
        it.put("sub/new.txt", "new\n");
    });
    let tab = it.opens(None);
    assert_eq!(it.rows(tab), ["Modified sub"]);
    assert_eq!(it.does(stage(tab, "sub", GitState::Modified)).unwrap_err().code(), ErrorCode::NotNow);
    it.git("w/site/sub", &["add", "."]);
    it.git("w/site/sub", &["commit", "-qm", "more"]);
    it.list(tab);
    assert!(it.diff(tab, &is("sub", GitState::Modified), false).contains("+Subproject commit"));
    it.does(stage(tab, "sub", GitState::Modified)).unwrap();
    assert_eq!(it.git("w/site", &["diff", "--cached", "--name-only"]), "sub\n");
    let discard = ChangesDiscard { tab, file: is("sub", GitState::Modified), trash: Some(true) };
    assert_eq!(it.does(discard).unwrap_err().code(), ErrorCode::NotNow);
    // Of a broken list of them only that is missing, which are some
    it.put(".gitmodules", "[broken\n");
    assert!(it.rows(tab).iter().any(|row| row.starts_with("Modified .gitmodules")));
}

/// v1's `diff_hunk_command…`: only what is a text on both sides has parts, and of a diff that is cut only those that are shown.
#[test]
fn a_part_is_only_offered_where_there_is_one() {
    let long = |word: &str| (0..9000).map(|n| if n % 3000 == 1 { format!("{word}\n") } else { format!("a line of the long one, number {n}\n") }).collect::<String>();
    let mut it = Machine::new(|it| {
        it.put("kind.txt", "a file\n");
        it.put("gone.txt", lines(&[]));
        it.put("long.txt", long("old"));
        it.put("line.txt", "short\n");
        it.commits("first");
        fs::remove_file(it.root.join("w/site/kind.txt")).unwrap();
        std::os::unix::fs::symlink("gone.txt", it.root.join("w/site/kind.txt")).unwrap();
        it.put("gone.txt", lines(&[(2, "TWO"), (18, "EIGHTEEN")]));
        it.git("w/site", &["add", "gone.txt"]);
        fs::remove_file(it.root.join("w/site/gone.txt")).unwrap();
        it.put("long.txt", long(&"new ".repeat(30_000)));
        it.put("line.txt", "x".repeat(300_000));
    });
    let tab = it.opens(None);
    let hunk = |text: &str, line: &str| Some(hunk_of(text, line));
    let text = it.diff(tab, &is("kind.txt", GitState::Modified), false);
    assert_eq!(it.does(ChangesStage { hunk: hunk(&text, "-a file"), ..stage(tab, "kind.txt", GitState::Modified) }).unwrap_err().code(), ErrorCode::NotNow);

    // Two parts are staged, and the file is gone: one comes out, and the other stays
    let state = it.list(tab).files.into_iter().find(|row| row.file.path == "gone.txt").unwrap().file.state;
    let text = it.diff(tab, &is("gone.txt", state), true);
    it.does(ChangesUnstage { hunk: hunk(&text, "+TWO"), ..unstage(tab, "gone.txt", state) }).unwrap();
    let left = it.git("w/site", &["diff", "--cached", "-U0", "--", "gone.txt"]);
    assert!(left.contains("+EIGHTEEN") && !left.contains("+TWO"), "{left}");

    // The first two of three have room
    let file = is("long.txt", GitState::Modified);
    let text = it.diff(tab, &file, false);
    let DiffView { note, .. } = it.sees(None).2;
    assert_eq!(text.lines().filter(|line| line.starts_with("@@")).count(), 2);
    assert!(text.ends_with('\n') && text.len() <= 256 << 10 && note.unwrap().as_str().contains("only the beginning"));
    let last = text.lines().rfind(|line| line.starts_with("@@")).map(|line| Line::new(line).unwrap());
    it.does(ChangesStage { hunk: last, ..stage(tab, "long.txt", GitState::Modified) }).unwrap();
    assert_eq!(it.git("w/site", &["diff", "--cached", "--numstat", "--", "long.txt"]), "1\t1\tlong.txt\n");
    // Of one that has no room at all some is shown
    let text = it.diff(tab, &is("line.txt", GitState::Modified), false);
    assert!(text.starts_with("@@") && text.len() <= 256 << 10 && it.sees(None).2.note.is_some());
}

/// The core is killed at each step of what else it does by git. No file is another then, and what isn't done yet can be done.
#[test]
fn what_breaks_off_can_be_done_again() {
    let files = || [lines(&[(2, "TWO"), (18, "EIGHTEEN")]), "b, staged\n".to_owned()];
    let staged = |it: &Machine| it.git("w/site", &["diff", "--cached", "-U0"]);
    let hunk = |it: &mut Machine, tab| {
        let text = it.diff(tab, &is("a.txt", GitState::Modified), false);
        Command::from(ChangesStage { hunk: Some(hunk_of(&text, "+TWO")), ..stage(tab, "a.txt", GitState::Modified) })
    };
    type Asks<'a> = &'a dyn Fn(&mut Machine, TabId) -> Command;
    type IsDone<'a> = &'a dyn Fn(&Machine) -> bool;
    let all: [(&str, Asks<'_>, IsDone<'_>); 4] = [
        ("Stages", &|_, tab| stage(tab, "a.txt", GitState::Modified).into(), &|it| staged(it).contains("+EIGHTEEN")),
        ("Stages", &hunk, &|it| staged(it).contains("+TWO") && !staged(it).contains("+EIGHTEEN")),
        ("Stages", &|_, tab| unstage(tab, "b.txt", GitState::Added).into(), &|it| staged(it).is_empty()),
        ("Commits", &|_, tab| ChangesCommit { tab, message: deckhand_protocol::text::Text::new("next").unwrap() }.into(), &|it| {
            staged(it).is_empty() && it.git("w/site", &["log", "--format=%s"]) == "next\nfirst\n"
        }),
    ];
    for (n, (work, asks, is_done)) in all.into_iter().enumerate() {
        for after in 0.. {
            let mut it = Machine::new(|it| {
                it.put("a.txt", lines(&[]));
                it.commits("first");
                it.put("b.txt", "b, staged\n");
                it.git("w/site", &["add", "b.txt"]);
                it.put("a.txt", &files()[0]);
            });
            let tab = it.opens(None);
            let (cores, steps, command) = (it.desk.cores(), it.steps(), asks(&mut it, tab));
            it.asks_only(command);
            steps.dies_in_all(after);
            it.desk.works(work);
            steps.forget();
            let is_over = it.desk.cores() == cores;
            assert_eq!(["a.txt", "b.txt"].map(|path| fs::read_to_string(it.root.join("w/site").join(path)).unwrap()), files(), "{n} after {after}");
            if !is_over {
                it.is_there_again();
                it.list(tab);
                if !is_done(&it) {
                    let command = asks(&mut it, tab);
                    it.asks_only(command);
                    it.works();
                }
            }
            assert!(is_done(&it), "{n} after {after}: {}", staged(&it));
            if is_over {
                assert!(after > 1, "{n}: it has steps");
                break;
            }
        }
    }
}

// ---- what a review found

/// A cancel ends git itself, and it isn't told as if it had taken too long.
#[test]
fn cancelling_running_commit_stops_worker_and_reports_honestly() {
    use deckhand_protocol::command::desk::RequestCancel;
    let mut it = Machine::new(|it| it.changes(&["a.txt"]));
    let tab = it.opens(None);
    it.does(stage(tab, "a.txt", GitState::Modified)).unwrap();
    let mut window = it.window();
    let req = it.desk.asks(&mut window, ChangesCommit { tab, message: deckhand_protocol::text::Text::new("msg").unwrap() });
    it.desk.asks(&mut window, RequestCancel { request: req });
    assert!(!it.desk.there.0.borrow().cancelled.is_empty(), "running git commit worker must be cancelled");
}

/// A project can be a folder of a larger repository, such as a home folder that is one. Others get the project's part, also if the folder
/// above is a project as well.
#[test]
fn browser_cannot_climb_above_project_into_ancestor_repo() {
    let mut it = Machine::with_project("w/site/sub", |it| it.changes(&["above.txt", "sub/app.txt"]));
    let mut page = it.desk.browser();
    let path = Some(it.handle(&page, "w/site/sub"));
    let list = it.asks(&mut page, ChangesList { tab: None, path }, true).unwrap();
    assert_eq!(names(&list.files), ["app.txt"]);
    assert!(list.problem.unwrap().as_str().contains("outside this folder"));
    // Whoever sits here sees all, by its path from the top
    let tab = it.opens(None);
    assert_eq!(it.rows(tab), ["Modified above.txt +1 -1", "Modified sub/app.txt +1 -1"]);
    // What the page names is the file that it was shown
    let mut look = |path: &str| it.asks(&mut page, ChangesSelect { tab, change: SelectedChange { file: is(path, GitState::Modified), scope: ChangeScope::Uncommitted, staged: false } }, true);
    assert!(look("app.txt").is_ok());
    assert_eq!(look("above.txt").unwrap_err().code(), ErrorCode::Stale);
    assert_eq!(it.desk.model().engine.handle(&it.at("w/site")), None);
}
#[test]
fn confined_agent_in_subfolder_project_cannot_read_parent_project_changes() {
    let mut it = Machine::new(|it| it.changes(&["above.txt", "sub/app.txt"]));
    it.project("w/site/sub");
    let mut agent = it.confined("w/site/sub");
    assert_eq!(names(&it.asks(&mut agent, ChangesList { tab: None, path: None }, true).unwrap().files), ["app.txt"]);
    // One that may reach farther says so
    let path = Some(arg(it.at("w/site").path().to_str().unwrap()));
    assert_eq!(it.asks(&mut agent, ChangesList { tab: None, path }, true).unwrap_err().code(), ErrorCode::OutOfReach);
}
/// Whoever has chosen nothing sees the changes of the folder that their own tree shows, and not of the one where somebody looked last.
#[test]
fn file_tree_without_selection_shows_viewed_subfolder_projects_changes() {
    let mut it = Machine::with_project("w/site/b", |it| it.changes(&["a/one.txt", "b/two.txt"]));
    it.project("w/site/a");
    it.opens(None);
    let page = it.desk.browser();
    for (folder, file) in [("w/site/b", "two.txt"), ("w/site/a", "one.txt")] {
        let root = it.handle(&page, folder);
        assert_eq!(names(&it.view(&page, &root).changes), [file]);
    }
}

/// What is changed where Atlas works is for the user, and each agent sees what is changed in its own session, also by a folder in it.
#[test]
fn atlas_session_guarded_and_own_session_agent_can_list_changes() {
    let mut it = Machine::new(|it| it.changes(&["a.txt", "sub/b.txt"]));
    let mut atlas = SessionId::here(1);
    let folder = it.at("w/site");
    it.desk.does(|cx| {
        // (the first number is of the session that the test has made by hand)
        _ = cx.new_id::<deckhand_protocol::id::Session>();
        atlas = crate::sessions::begin(cx, true);
        super::super::works_in(cx, atlas, Some(OpenIn { folder, project: None, alone: false }));
    });
    let mut agent = it.confined("w/site");
    assert_eq!(it.asks(&mut agent, ChangesOpen { session: Some(atlas), path: None }, true).unwrap_err().code(), ErrorCode::UserOnly);
    for path in [None, Some(arg("sub"))] {
        assert_eq!(names(&it.asks(&mut agent, ChangesList { tab: None, path }, true).unwrap().files), ["a.txt", "sub/b.txt"]);
    }
}

/// The first line of a branch's last commit is somebody's text.
#[test]
fn worktree_list_redacts_secrets_and_host_paths_in_branch_subjects() {
    let secret = concat!("password", "=hunter2", "hunter2");
    let mut it = Machine::new(|it| {
        it.changes(&["a.txt"]);
        it.git("w/site", &["switch", "-qc", "topic"]);
        it.commits(&format!("fix /Users/alice/private/doc.md {secret}"));
        it.git("w/site", &["switch", "-q", "main"]);
    });
    let mut page = it.desk.browser();
    let path = Some(it.handle(&page, "w/site"));
    let list = it.asks(&mut page, WorktreeList { path }, true).unwrap();
    let subject = list.branches.iter().find(|it| it.name.as_str() == "topic").unwrap().subject.as_ref().unwrap().as_str();
    assert!(subject.starts_with("fix ") && !subject.contains("hunter2") && !subject.contains("/Users/alice"), "{subject}");
}

/// A conflict's diff is of both sides at once.
#[test]
fn large_conflicted_diff_truncates_without_panicking() {
    let mut it = Machine::new(|it| {
        it.put("c.txt", "base\n");
        it.commits("base");
        it.git("w/site", &["branch", "side"]);
        for (branch, line) in [("main", "b"), ("side", "a")] {
            it.git("w/site", &["switch", "-q", branch]);
            it.put("c.txt", line.repeat(200_000));
            it.commits(branch);
        }
        // (it ends with an error, since there is a conflict)
        it.git("w/site", &["-c", "alias.joins=!git merge -q main >/dev/null || true", "joins"]);
    });
    let tab = it.opens(None);
    let text = it.diff(tab, &is("c.txt", GitState::Conflicted), false);
    assert!(text.starts_with("@@@") && text.len() <= 256 << 10 && it.sees(None).2.note.is_some());
}
