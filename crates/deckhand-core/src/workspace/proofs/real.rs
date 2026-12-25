//! Git's own files, as git itself makes them on this machine: what is read of them here is what `git worktree list` says.

use std::{fs, path::Path, process::Command as Program};

use super::*;
use crate::{
    engine::testing::disk::{Steps, real},
    workspace::git::{self, Head},
};

/// In a folder of its own, with nothing of this user's settings.
fn git(home: &Path, folder: &Path, args: &[&str]) -> String {
    let mut git = Program::new("git");
    git.env_clear().env("PATH", std::env::var_os("PATH").unwrap()).env("HOME", home).env("GIT_CONFIG_NOSYSTEM", "1").current_dir(folder);
    git.args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"]).args(args);
    let did = git.output().expect("there is a git");
    assert!(did.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&did.stderr));
    String::from_utf8(did.stdout).unwrap()
}
/// `git worktree list --porcelain`, each as `folder branch-or-commit locked missing`.
fn as_git_says(text: &str) -> Vec<String> {
    let one = |of: &str| {
        let has = |key: &str| of.lines().find_map(|line| line.strip_prefix(key)).map(str::trim);
        let head = has("branch refs/heads/").or_else(|| has("HEAD ")).unwrap_or_default();
        format!("{} {head} locked={} missing={}", has("worktree ").unwrap(), has("locked").is_some(), has("prunable").is_some())
    };
    let mut all: Vec<_> = text.split("\n\n").filter(|of| !of.trim().is_empty()).map(one).collect();
    all[1..].sort();
    all
}
fn as_we_read(found: &git::Repository) -> Vec<String> {
    let one = |it: &git::Checkout| {
        let head = match &it.head {
            Head::Branch(name) | Head::Detached(name) => name.as_str(),
            Head::Unknown => "?",
        };
        format!("{} {head} locked={} missing={}", it.folder.path().display(), it.locked, it.missing)
    };
    let mut all: Vec<_> = found.checkouts.iter().map(one).collect();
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
            assert_eq!(git::belongs(&mut files, &at(&root.join(inside))), Some((at(&root.join(top)), common.clone())), "{inside}");
        }
        for (folder, is_one) in [("site", true), ("fix", true), ("site/src", false), ("home", false)] {
            assert_eq!(git::checkout_of(&mut files, &at(&root.join(folder))).is_some(), is_one, "{folder}");
        }
        let said = as_git_says(&git(&["worktree", "list", "--porcelain"]));
        assert_eq!(as_we_read(&git::read(&mut files, &common)), said);
        assert_eq!(said.len(), 5);

        // One that lies, beside those that git made.
        let fake = root.join("fake");
        fs::create_dir(&fake).unwrap();
        fs::copy(root.join("fix/.git"), fake.join(".git")).unwrap();
        assert_eq!(git::checkout_of(&mut files, &at(&fake)), None);
        // One that was moved by hand: git's record still says the old place, so neither of the two is one.
        fs::rename(root.join("fix"), root.join("moved")).unwrap();
        assert_eq!(git::checkout_of(&mut files, &at(&root.join("moved"))), None);
        assert_eq!(as_we_read(&git::read(&mut files, &common)), as_git_says(&git(&["worktree", "list", "--porcelain"])));
    }
}
