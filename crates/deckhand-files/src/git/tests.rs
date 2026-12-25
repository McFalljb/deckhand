//! Another user's repository. A test can't make one, so here the test is another user.

use super::*;
use std::{fs, os::unix::fs::symlink};

#[derive(Clone)]
struct Go;
impl Gate for Go {
    fn through(&self, act: &mut dyn FnMut()) -> bool {
        act();
        true
    }
    fn goes_on(&self) -> bool {
        true
    }
    fn is_stopped(&self) -> bool {
        false
    }
}

#[test]
fn another_users_repository_is_used_only_if_the_users_settings_name_it() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let at = |path: &str| root.join(path);
    fs::create_dir_all(at("home/x")).unwrap();
    let home = at("home").display().to_string();
    let of_home = |name: &str| format!("{home}/{name}");
    let env = [("PATH", std::env::var("PATH").unwrap()), ("HOME", home.clone()), ("GIT_CONFIG_SYSTEM", of_home("system")), ("GIT_CONFIG_GLOBAL", of_home("settings"))];
    let env: BTreeMap<String, String> = env.map(|(name, is)| (name.into(), is)).into();
    let theirs = |folder: &Path| {
        let mut git = std::process::Command::new("git");
        git.env_clear().envs(&env).current_dir(folder);
        git
    };
    let plain = |args: &[&str]| assert!(theirs(&root).args(args).output().unwrap().status.success(), "{args:?}");
    let settings = |system: &str, user: &str| {
        fs::write(at("home/system"), system).unwrap();
        fs::write(at("home/settings"), format!("[user]\nname = t\nemail = t@example.invalid\n{user}")).unwrap();
    };
    settings("", "");
    plain(&["init", "-q", "home/x/r"]);
    plain(&["-C", "home/x/r", "commit", "-q", "--allow-empty", "-m", "one"]);
    plain(&["-C", "home/x/r", "worktree", "add", "-q", "../w"]);
    symlink(at("home/x"), at("alias")).unwrap();

    let git = |guests| Git::new(Arc::new(env.clone()), guests, Duration::from_secs(60), Go);
    let (guarded, git) = (git(vec![at("home/x")]), git(vec![]));
    let other = me() + 1;
    // found, and found to be as it was recorded, both or neither, and whenever git itself would use it
    let is_used = |name: &str| {
        let (path, mine) = (at(name), git.find(&at(name)).unwrap().unwrap());
        let is_used = match git.find_as(other, &path) {
            Ok(found) => found.unwrap() == mine,
            Err(GitError::NotOurs(_)) => false,
            Err(error) => panic!("{error:?}"),
        };
        assert_eq!(git.allowed(other, &path, |owner| mine.repository.check(&[], owner)).is_ok(), is_used);
        let own = theirs(&path).env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1").args(["rev-parse", "HEAD"]).output().unwrap();
        assert_eq!(own.status.success(), is_used, "{name}");
        is_used
    };

    let (r, x) = (at("home/x/r").display().to_string(), at("home/x").display().to_string());
    let safe = |paths: &[&str]| paths.iter().map(|path| format!("[safe]\ndirectory = \"{path}\"\n")).collect::<String>();
    // the repository itself, and its worktree beside it
    for (paths, wanted) in [
        (&[][..], (false, false)),
        (&["*"], (true, true)),
        (&["*", ""], (false, false)),
        (&["", "*"], (true, true)),
        (&[&r], (true, false)),
        (&[&format!("{r}/")], (true, false)),
        (&["~/x/w"], (false, true)),
        (&["~/x/*"], (true, true)),
        (&[&x], (false, false)),
        (&[&format!("{x}/r/*")], (false, false)),
        (&[&format!("{x}/*"), "", &r], (true, false)),
        (&[&r, "/nowhere"], (true, false)),
        (&["x/r", "r"], (false, false)),
        (&["/*"], (true, true)),
    ] {
        settings("", &safe(paths));
        assert_eq!((is_used("home/x/r"), is_used("home/x/w")), wanted, "{paths:?}");
        settings(&safe(paths), "");
        assert_eq!((is_used("home/x/r"), is_used("home/x/w")), wanted, "for the machine: {paths:?}");
    }
    // the user has the last word
    settings(&safe(&["*"]), &safe(&[""]));
    assert!(!is_used("home/x/r"));
    // by another way to it
    settings("", &safe(&[&at("alias/r").display().to_string()]));
    assert!(git.find_as(other, &at("home/x/r")).is_ok());

    // its `.git` file can be another user's by itself
    settings("", "");
    assert!(matches!(look_at(&at("home/x/w"), Some(other)), Err(GitError::NotOurs(path)) if path == at("home/x/w/.git")));
    // it can't vouch for itself
    plain(&["-C", "home/x/r", "config", "safe.directory", "*"]);
    assert!(!is_used("home/x/r"));
    // settings that can't be read allow nothing
    settings("", "[safe]\ndirectory\n");
    assert!(matches!(git.find_as(other, &at("home/x/r")), Err(GitError::NotOurs(_))));
    // and a guest that can write to it is still one
    settings("", &safe(&["*"]));
    assert!(matches!(guarded.find_as(other, &at("home/x/r")), Err(GitError::Guest(_))));
}
