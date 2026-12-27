//! Git's own files, as git itself makes them on this machine: what is read of them here is what `git worktree list` says.

use std::{fs, path::Path, process::Command as Program};

use super::*;
use crate::{
    engine::testing::disk::{Steps, real},
    workspace::git,
};

/// In a folder of its own, with nothing of this user's settings.
pub(super) fn git(home: &Path, folder: &Path, args: &[&str]) -> String {
    let mut git = Program::new("git");
    git.env_clear().env("PATH", std::env::var_os("PATH").unwrap()).env("HOME", home).env("GIT_CONFIG_NOSYSTEM", "1").current_dir(folder);
    git.args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"]).args(args);
    let did = git.output().expect("there is a git");
    assert!(did.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&did.stderr));
    String::from_utf8(did.stdout).unwrap()
}
/// `git worktree list --porcelain`: each folder, and whether that is there.
fn as_git_says(text: &str) -> Vec<String> {
    let one = |of: &str| {
        let folder = of.lines().find_map(|line| line.strip_prefix("worktree ")).unwrap();
        format!("{folder} missing={}", of.lines().any(|line| line.starts_with("prunable")))
    };
    let mut all: Vec<_> = text.split("\n\n").filter(|of| !of.trim().is_empty()).map(one).collect();
    all[1..].sort();
    all
}
fn as_we_read(found: &git::Repository) -> Vec<String> {
    let mut all: Vec<_> = found.checkouts.iter().map(|it| format!("{} missing={}", it.folder.path().display(), it.is.is_none())).collect();
    all[1..].sort();
    all
}

#[test]
fn what_we_read_of_a_repository_is_what_git_says() {
    for relative in [false, true] {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let (home, site) = (root.join("home"), root.join("site"));
        [&home, &site.join("src/deep")].iter().for_each(|folder| fs::create_dir_all(folder).unwrap());
        let git = |args: &[&str]| git(&home, &site, args);
        git(&["init", "-q"]);
        fs::write(site.join("a.txt"), "a\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "first"]);
        // (`worktree.useRelativePaths` came with git 2.48. An older one writes whole paths, and that is the first round again)
        let how = if relative { "worktree.useRelativePaths=true" } else { "worktree.useRelativePaths=false" };
        for (name, args) in [("fix", &["-b", "topic/fix"][..]), ("loose", &["--detach"]), ("locked", &["-b", "kept"]), ("gone", &["-b", "gone"])] {
            git(&[&["-c", how, "worktree", "add", "-q"][..], args, &[root.join(name).to_str().unwrap()]].concat());
        }
        git(&["worktree", "lock", root.join("locked").to_str().unwrap()]);
        fs::remove_dir_all(root.join("gone")).unwrap();

        let mut files = real(&home, &Steps::default());
        let at = |path: &Path| place(path.to_str().unwrap());
        let common = at(&site.join(".git"));
        for (inside, top) in [("site", "site"), ("site/src/deep", "site"), ("fix", "fix"), ("loose", "loose")] {
            assert_eq!(git::belongs(&mut files, &at(&root.join(inside))).unwrap(), Some((at(&root.join(top)), common.clone())), "{inside}");
        }
        for (folder, is_one) in [("site", true), ("fix", true), ("site/src", false), ("home", false)] {
            assert_eq!(git::checkout_of(&mut files, &at(&root.join(folder))).unwrap().is_some(), is_one, "{folder}");
        }
        let said = as_git_says(&git(&["worktree", "list", "--porcelain"]));
        assert_eq!(as_we_read(&git::read(&mut files, &common).unwrap().unwrap()), said);
        assert_eq!(said.len(), 5);

        // One that lies, beside those that git made.
        let fake = root.join("fake");
        fs::create_dir(&fake).unwrap();
        fs::copy(root.join("fix/.git"), fake.join(".git")).unwrap();
        assert_eq!(git::checkout_of(&mut files, &at(&fake)).unwrap(), None);
        // One that was moved by hand: git's record still says the old place, so neither of the two is one.
        fs::rename(root.join("fix"), root.join("moved")).unwrap();
        assert_eq!(git::checkout_of(&mut files, &at(&root.join("moved"))).unwrap(), None);
        assert_eq!(as_we_read(&git::read(&mut files, &common).unwrap().unwrap()), as_git_says(&git(&["worktree", "list", "--porcelain"])));
    }
}
/// v1's `project_files_leave_out_deleted_tracked`, and `files_tree_git_ignored_and_changes` as far as it is about what git ignores: also in a
/// folder of a repository, and in one within another.
#[test]
fn files_are_found_as_git_has_them() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let mut desk = Desk::on_this_machine(&root);
    let (home, site) = (root.join(&crate::engine::testing::HOME[1..]), root.join("site"));
    for (file, text) in [("a file.txt", ""), ("gone.txt", ""), ("src/ä.txt", "needle"), ("src/build/x.txt", "needle"), (".gitignore", "build/\n*.log\n"), ("sub/deep/z.txt", "")] {
        let file = site.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    fs::create_dir_all(&home).unwrap();
    git(&home, &site.join("sub"), &["init", "-q"]);
    git(&home, &site, &["init", "-q"]);
    git(&home, &site, &["add", "a file.txt", "gone.txt", ".gitignore"]);
    fs::remove_file(site.join("gone.txt")).unwrap();
    fs::write(site.join("debug.log"), "").unwrap();

    desk.does(|cx| crate::launch::users_environment(cx, [("PATH".to_owned(), std::env::var("PATH").unwrap())].into()));
    let at = |path: &Path| path.to_str().unwrap().to_owned();
    let mut window = trees::a_window(&mut desk, &at(&site));
    let ignored = |desk: &mut Desk, window: &mut Someone| {
        let rows = trees::view(desk, window).tree.rows;
        rows.into_iter().map(|row| (row.name, row.git.is_some())).collect::<Vec<_>>()
    };
    let has = |name: &str, is: bool| (name.to_owned(), is);
    let closed = [has("src", false), has("sub", false), has(".gitignore", false), has("a file.txt", false), has("debug.log", true)];
    assert_eq!(ignored(&mut desk, &mut window), closed);
    for folder in ["src", "sub", "sub/deep"] {
        trees::opens(&mut desk, &mut window, folder, true).unwrap();
    }
    let open = [&[has("src", false), has("build", true), has("ä.txt", false), has("sub", false), has("deep", false), has("z.txt", false)], &closed[2..]].concat();
    assert_eq!(ignored(&mut desk, &mut window), open);

    let mut found = |root: &Path, query| {
        let mut all = finds::find(&mut desk, &mut window, finds::ask(root, query)).unwrap().0;
        all.sort();
        all
    };
    assert_eq!(found(&site, "t"), [".gitignore", "a file.txt", "src/ä.txt"]);
    assert_eq!(found(&site.join("src"), "txt"), ["ä.txt"]);
    assert_eq!(found(&site.join("sub"), "txt"), ["deep/z.txt"]);
    let hits = finds::search(&mut desk, &mut window, "needle").unwrap().hits;
    assert_eq!(hits.into_iter().map(|hit| hit.path).collect::<Vec<_>>(), ["src/ä.txt"]);

    // Git says of a folder that it can't look into it, and nothing of what is in there.
    let locked = |mode| fs::set_permissions(site.join("sub/deep"), std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    locked(0);
    let sub = arg(&at(&site.join("sub")));
    does(&mut desk, &mut window, ProjectAdd { what: NewProject::Folder(FolderProject { folder: sub, machine: None }) }).unwrap();
    trees::lists(&mut desk);
    let seen = finds::search(&mut desk, &mut window, "needle").unwrap();
    locked(0o755);
    assert_eq!((seen.hits, seen.problem.map(|it| it.to_string())), (vec![], Some("A folder in here can't be read.".into())));

    // Git still names what was in a folder that is a link now. Only whoever sits here is told of what is behind it.
    for folder in [site.join("old"), root.join("elsewhere")] {
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("kept.txt"), "").unwrap();
    }
    git(&home, &site, &["add", "old/kept.txt"]);
    fs::remove_dir_all(site.join("old")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), site.join("old")).unwrap();
    let mut script = desk.program(crate::engine::testing::for_script());
    let [here, elsewhere] = [&mut window, &mut script].map(|who| finds::find(&mut desk, who, finds::ask(&site, "kept")).unwrap());
    assert_eq!((here, elsewhere), ((vec!["old/kept.txt".into()], 0), (vec![], 0)));
}
