//! Which files are never listed or read. The rules are the core's ([`deckhand_files::credentials`]). This adds what
//! only a search in a project needs: git's own folder and any name that speaks of a secret are hidden, too.

use std::{
    fs::{File, Metadata},
    path::{Path, PathBuf},
};

use deckhand_files::credentials::{self, Credentials};
pub use deckhand_files::credentials::{Account, Agent, Places};
#[cfg(unix)]
use deckhand_files::read::{self, Links, Of};

/// How the names of the files start that a replace writes beside the project's: one that is still there may
/// have the only copy of a text.
pub const BESIDE: &str = ".deckhand-replace-";

/// pi's folder, as pi and the core read `PI_CODING_AGENT_DIR` (`pi_agent_dir`, src/core/settings_files.odin):
/// `~` is the home folder, and one that is not whole is not taken.
pub fn pi_dir(home: &Path, said: Option<&str>) -> PathBuf {
    let said = said.map(|said| match said.strip_prefix('~') {
        Some("") => home.into(),
        Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(said),
    });
    said.filter(|dir| dir.is_absolute()).unwrap_or_else(|| home.join(".pi/agent"))
}

/// Whether a file's name alone says that it holds a secret.
pub fn is_secret_name(path: &Path) -> bool {
    path.file_name().is_some_and(|name| credentials::is_secret_name(&name.to_string_lossy()))
}

pub struct Guard(Credentials);

impl Guard {
    pub fn new(places: &Places) -> Self {
        Self(Credentials::new(places))
    }

    /// Whether a project can be there: not the whole disk, the home folder or what is above it, nor in a
    /// place for secrets.
    pub fn refuses_root(&self, root: &Path) -> bool {
        // (asked of something in it: a project may be called `id_rsa-tools`)
        !root.is_absolute() || root.to_str().is_none() || self.0.is_at_or_above_home(root) || self.0.is_secret_place(&root.join("a")) || is_gits(root)
    }

    /// Whether the file at `path`, which no link is a part of, is hidden.
    pub fn hides(&self, path: &Path) -> bool {
        // (elsewhere the rules, which are of paths with `/`, say nothing, and nothing tells which file an open one is)
        cfg!(not(unix))
            || path.to_str().is_none()
            || is_secret_name(path)
            || path.file_name().is_none_or(|name| name.to_string_lossy().to_lowercase().starts_with(BESIDE))
            || is_gits(path)
            || self.0.is_secret_place(path)
            || self.0.is_credential_file(path)
    }

    /// Whether nothing of the file at `path` may be shown: by that name, by the one a link of it leads to, or
    /// as another name of a sign-in file. `path` has no dots in it.
    pub fn withholds(&self, path: &Path) -> bool {
        self.hides(path) || path.canonicalize().is_ok_and(|real| self.hides(&real)) || path.metadata().is_ok_and(|file| self.0.is_sign_in((&file).into()))
    }

    /// Opens the file that `path` is, or that a link there leads to, to read it, and says where it is. `None`
    /// for one that is hidden by either name, is a sign-in file, is larger than `most` or is no file.
    #[cfg(unix)]
    pub fn open_linked(&self, path: &Path, most: u64) -> Option<(File, PathBuf)> {
        if self.hides(path) {
            return None;
        }
        // An atomic save can unlink the opened inode before its real name is checked.
        // Reopen under the same rules, never using the unnamed file or retrying a refusal.
        for _ in 0..3 {
            let file = match read::open(path, Links::Follow, Of::Anyone(&self.0)) {
                Err(read::ReadError::Missing) => continue,
                other => other.ok()?,
            };
            let real = file.real().to_owned();
            return (file.stamp().size <= most && !self.hides(&real)).then(|| (file.into_file(), real));
        }
        None
    }

    /// Opens a file of `root` to read it: never through a link, and not what is hidden, whatever was
    /// swapped for it since it was listed. `None` too for one that is larger than `most` or no file.
    #[cfg(unix)]
    pub fn open(&self, root: &Path, path: &Path, most: u64) -> Option<File> {
        use std::os::unix::fs::MetadataExt as _;
        let file = open_as_it_is(path)?;
        let about = file.metadata().ok()?;
        if !about.is_file() || about.len() > most || self.0.is_sign_in((&about).into()) {
            return None;
        }
        let real = path_of(&file)?;
        // (of a file with two names a Mac may say the other, when somebody else has just opened that)
        let is_there = real == path || (about.nlink() > 1 && real.starts_with(root) && !self.hides(&real));
        (path.starts_with(root) && is_there).then_some(file)
    }

    #[cfg(not(unix))]
    pub fn open_linked(&self, _: &Path, _: u64) -> Option<(File, PathBuf)> {
        None
    }

    #[cfg(not(unix))]
    pub fn open(&self, _: &Path, _: &Path, _: u64) -> Option<File> {
        None
    }
}

/// Whether it is git's own folder or in one.
fn is_gits(path: &Path) -> bool {
    path.iter().any(|part| part.eq_ignore_ascii_case(".git"))
}

#[cfg(unix)]
fn id_of(file: &Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    Some((file.dev(), file.ino()))
}

#[cfg(not(unix))]
fn id_of(_: &Metadata) -> Option<(u64, u64)> {
    None
}

/// Whether the two are names of one file, by a link of either kind too.
pub fn same_file(a: &Path, b: &Path) -> bool {
    let id = |path: &Path| std::fs::metadata(path).ok().and_then(|file| id_of(&file));
    // (where nothing tells which file one is, by where it is: a hard link is another then)
    let is_there = || cfg!(not(unix)) && real_path(a).is_some_and(|a| Some(a) == real_path(b));
    a == b || id(a).is_some_and(|a| Some(a) == id(b)) || is_there()
}

/// No link is followed, on a Mac not one on the way either. (Elsewhere [`path_of`] tells.)
#[cfg(target_os = "macos")]
const NO_LINK: i32 = libc::O_NOFOLLOW_ANY;
#[cfg(all(unix, not(target_os = "macos")))]
const NO_LINK: i32 = libc::O_NOFOLLOW;

/// A file or a folder; it does not wait for the other end of a pipe.
#[cfg(unix)]
pub(crate) fn open_as_it_is(path: &Path) -> Option<File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    File::options().read(true).custom_flags(NO_LINK | libc::O_NONBLOCK).open(path).ok()
}

/// Whether the open folder `dir` is still the one at `path`, and no link is on the way there.
#[cfg(unix)]
pub(crate) fn is_folder_at(dir: &File, path: &Path) -> bool {
    let there = open_as_it_is(path).filter(|there| path_of(there).is_some_and(|real| real == path));
    let id = |file: &File| file.metadata().ok().and_then(|about| id_of(&about));
    there.is_some_and(|there| id(&there).is_some() && id(&there) == id(dir))
}

/// Where a file or a folder really is, with its name as the disk has it. `None`: it is not there.
#[cfg(unix)]
pub fn real_path(path: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt as _;
    path_of(&File::options().read(true).custom_flags(libc::O_NONBLOCK).open(path).ok()?)
}

#[cfg(not(unix))]
pub fn real_path(path: &Path) -> Option<PathBuf> {
    let real = path.canonicalize().ok()?;
    // (Windows says `\\?\C:\a`, which git and others do not take: `C:\a`, where that is the same)
    let plain = real.to_str().and_then(|real| real.strip_prefix(r"\\?\")).map(PathBuf::from);
    let plain = plain.filter(|plain| plain.is_absolute() && plain.canonicalize().is_ok_and(|is| is == real));
    Some(plain.unwrap_or(real))
}

/// Where an open file is, after every link on the way to it.
#[cfg(unix)]
fn path_of(file: &File) -> Option<PathBuf> {
    use std::os::fd::AsFd as _;
    read::real_path(file.as_fd()).ok()
}

#[cfg(all(test, unix))] // (elsewhere everything is hidden)
mod tests {
    use super::*;

    fn guard(home: &Path, codex: Option<&str>) -> Guard {
        Guard::new(&Places { home: Some(home.into()), codex: codex.map(Into::into), data: home.join("data"), ..Default::default() })
    }

    /// As src/fsio/cred_test.odin and src/core/worktrees.odin have it.
    #[test]
    fn hides_what_the_core_hides() {
        let guard = guard(Path::new("/Users/me"), Some("/w/codex"));
        for path in [
            "/p/.env",
            "/p/.env.local",
            "/p/a/my-secrets.txt",
            "/p/Credentials.swift",
            "/p/ID_RSA",
            "/p/id_ed25519.pub",
            "/p/tls.PEM",
            "/p/x.jks",
            "/p/auth.json",
            "/p/.npmrc",
            "/p/.git/config",
            "/p/sub/.git",
            "/p/.deckhand-replace-12-3",
            "/p/.Deckhand-Replace-12-3",
            "/Users/me/.ssh/config",
            "/Users/me/.aws/x",
            "/Users/me/.docker/config.json",
            "/Users/me/.config/gh/hosts.yml",
            "/Users/me/Library/Keychains/a",
            "/Users/me/.pi/agent/intercom/a",
            "/Users/me/.pi/agent/mcp-auth.json",
            "/Users/me/.pi/agent/cursor-sdk-1.json",
            "/Users/me/.pi/agent/x/tokens/a.md",
            "/Users/me/.pi/agent/x/token.txt",
            "/Users/me/.claude/projects/a.jsonl",
            "/Users/me/.claude/history.jsonl",
            "/Users/me/.codex/sessions/a",
            "/w/codex/log/a.txt",
            "/Users/me/.copilot/config.json",
            "/Users/me/.gemini/settings.json",
            "/Users/me/data/web_push_vapid.json",
            "/p/.claude.json",
        ] {
            assert!(guard.hides(Path::new(path)), "{path}");
        }
        for path in [
            "/p/src/main.rs",
            "/p/environment.ts",
            "/p/.github/workflows/ci.yml",
            "/p/tokenizer.rs",
            "/p/.gitignore",
            "/p/keys.json",
            "/Users/me/code/a.md",
            "/Users/me/.pi/agent/extensions/token.ts",
            "/Users/me/.pi/agent/AGENTS.md",
            "/Users/me/.claude/CLAUDE.md",
            "/Users/me/.claude/skills/a/SKILL.md",
            "/Users/me/.codex/config.toml",
            "/w/codex/prompts/a.md",
            "/Users/me/.gemini/GEMINI.md",
        ] {
            assert!(!guard.hides(Path::new(path)), "{path}");
        }
        assert!(guard.hides(Path::new(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"/p/\xff"))), "nobody could name it");
        for root in ["", "/", "/Users", "/Users/me", "/users/ME", "/Users/me/.ssh", "/p/.git", "rel"] {
            assert!(guard.refuses_root(Path::new(root)), "{root}");
        }
        assert!(!guard.refuses_root(Path::new("/Users/me/code")) && !guard.refuses_root(Path::new("/p")));
    }

    /// The cases that the core and pi's extension go by. Of what those only leave out of a listing, a search shows nothing either.
    #[test]
    fn every_recorded_path_gets_its_verdict() {
        let said: serde_json::Value = serde_json::from_str(include_str!("../../../../tests/credential-paths/cases.json")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let place = |said: &str| said.strip_prefix("@data/").map_or_else(|| root.join("me").join(&said[2..]), |rest| root.join("me/data/antigravity").join(rest));
        for file in said["files"].as_array().unwrap() {
            let file = place(file.as_str().unwrap());
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        let guard = guard(&root.join("me"), None);
        let more = ["~/.ssh/id_rsa", "~/proj/.env.example", "~/proj/auth.json", "~/proj/.env"];
        for case in said["cases"].as_array().unwrap() {
            let path = case["path"].as_str().unwrap();
            assert_eq!(guard.hides(&place(path)), case["credential"] == true || more.contains(&path), "{path}");
        }
    }

    #[test]
    fn an_account_anywhere_is_told_by_its_sign_in() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for file in ["work/.claude.json", "cx/auth.json", "cx/config.toml", "plain/config.toml"] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), "x").unwrap();
        }
        let guard = guard(&root.join("me"), None);
        for (path, hidden) in [("work/projects/a.jsonl", true), ("work/CLAUDE.md", false), ("cx/sessions/b", true), ("cx/config.toml", false), ("plain/sessions/b", false)] {
            assert_eq!(guard.hides(&root.join(path)), hidden, "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_sign_in_file_has_no_other_name_and_a_link_leads_nowhere() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (home, project) = (root.join("me"), root.join("p"));
        for dir in [home.join(".codex"), home.join(".ssh"), project.clone()] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(home.join(".codex/auth.json"), "token").unwrap();
        std::fs::write(home.join(".ssh/notes"), "token").unwrap();
        std::fs::write(project.join("a.txt"), "text").unwrap();
        std::fs::write(project.join("empty"), "").unwrap();
        std::fs::hard_link(home.join(".codex/auth.json"), project.join("hard.txt")).unwrap();
        std::os::unix::fs::symlink(project.join("a.txt"), project.join("soft.txt")).unwrap();
        std::os::unix::fs::symlink(home.join(".ssh"), project.join("ssh")).unwrap();
        std::fs::create_dir(project.join("in")).unwrap();
        std::fs::write(project.join("in/b.txt"), "text").unwrap();
        std::os::unix::fs::symlink(project.join("in"), project.join("by")).unwrap();
        let guard = guard(&home, None);
        let opens = |name: &str| guard.open(&project, &project.join(name), 1 << 20).is_some();
        assert!(opens("a.txt") && opens("in/b.txt") && opens("empty"));
        // (the last is `a.txt` on a disk that takes any case for the same: the one that was listed is meant)
        for name in ["hard.txt", "soft.txt", "ssh/notes", "by/b.txt", "gone", ".", "A.TXT"] {
            assert!(!opens(name), "{name}");
        }
        assert!(guard.open(&project, &project.join("a.txt"), 3).is_none(), "larger than was asked for");
        // one that may be a link is where that leads, and what is hidden there stays so
        let leads = |name: &str| guard.open_linked(&project.join(name), 1 << 20).map(|(_, at)| at);
        std::fs::write(project.join(".env"), "KEY=1").unwrap();
        std::os::unix::fs::symlink(project.join(".env"), project.join("env.txt")).unwrap();
        assert_eq!((leads("a.txt"), leads("soft.txt"), leads("empty")), (Some(project.join("a.txt")), Some(project.join("a.txt")), Some(project.join("empty"))));
        std::os::unix::fs::symlink(project.join("a.txt"), project.join(".env.local")).unwrap();
        for name in ["hard.txt", "ssh/notes", ".env", "env.txt", ".env.local", "gone", "."] {
            assert_eq!(leads(name), None, "{name}");
        }
        assert!(guard.withholds(&project.join("env.txt")) && !guard.withholds(&project.join("soft.txt")));
        assert!(guard.open_linked(&project.join("a.txt"), 3).is_none());
    }

    /// Whoever gives a sign-in's file another date of birth, such as a backup that is put back, makes no other file of it.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_sign_in_that_gets_another_birth_is_still_one() {
        use std::{fs::FileTimes, os::macos::fs::FileTimesExt as _, time::Duration};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (sign_in, link) = (root.join("me/.codex/auth.json"), root.join("p/notes.txt"));
        for file in [&sign_in, &link] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        }
        std::fs::write(&sign_in, "token").unwrap();
        std::fs::hard_link(&sign_in, &link).unwrap();
        let guard = guard(&root.join("me"), None);
        let born = || link.metadata().unwrap().created().unwrap();
        let was = born();
        File::options().write(true).open(&sign_in).unwrap().set_times(FileTimes::new().set_created(was - Duration::from_secs(1_000))).unwrap();
        assert_ne!(born(), was);
        assert!(guard.withholds(&link) && guard.open_linked(&link, 100).is_none() && guard.open(&root.join("p"), &link, 100).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_with_two_names_is_there_by_both_while_both_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join("a"), "text").unwrap();
        std::fs::hard_link(root.join("a"), root.join("b")).unwrap();
        let guard = guard(&root.join("me"), None);
        std::thread::scope(|scope| {
            for name in ["a", "b"] {
                let (guard, root) = (&guard, &root);
                scope.spawn(move || assert!((0..5_000).all(|_| guard.open(root, &root.join(name), 100).is_some()), "{name}"));
            }
        });
    }

    // As `credential_ids` (src/core/settings_files.odin) has them: each under another name, which says nothing.
    #[cfg(unix)]
    #[test]
    fn every_sign_in_the_core_knows_is_known_under_any_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (home, project) = (root.join("me"), root.join("p"));
        std::fs::create_dir_all(&project).unwrap();
        let sign_ins = [
            "data/web_push_vapid.json",
            "data/web_push_subscriptions.json",
            "data/antigravity/profiles/work/antigravity-acp/acp_token.json",
            ".pi/agent/auth.json",
            ".pi/agent/oauth.json",
            ".pi/agent/mcp-auth.json",
            ".pi/agent/models-store.json",
            ".pi/agent/cursor-sdk-2.json",
            ".pi/agent/intercom/anything",
            ".claude.json",
            ".claude/.credentials.json",
            ".claude-work/.claude.json",
            ".config/claude-home/.credentials.json",
            ".codex/auth.json",
            "codex-elsewhere/auth.json",
            "claude-by-hand/.credentials.json",
            "codex-by-hand/auth.json",
            "antigravity-by-hand/antigravity-acp/acp_token.json",
            ".gemini/antigravity-acp/acp_token.json",
            ".gemini-work/antigravity-acp/acp_token.json",
            ".copilot/config.json",
            ".copilot/providers.json",
            ".copilot/mcp-config.json",
            ".copilot/permissions-config.json",
            ".copilot/session-store.db",
        ];
        let others = [".pi/agent/settings.json", ".claude/settings.json", ".codex/config.toml", ".copilot/settings.json", "data/keys.json"];
        for (n, file) in sign_ins.iter().chain(&others).enumerate() {
            let file = home.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "made up").unwrap();
            std::fs::hard_link(&file, project.join(format!("{n}.txt"))).unwrap();
        }
        let by_hand = |(name, agent)| Account { agent, dir: home.join(format!("{name}-by-hand")), removed: false };
        let guard = Guard::new(&Places {
            home: Some(home.clone()),
            codex: Some(home.join("codex-elsewhere")),
            data: home.join("data"),
            accounts: [("claude", Agent::Claude), ("codex", Agent::Codex), ("antigravity", Agent::Antigravity)].map(by_hand).into(),
            ..Default::default()
        });
        for (n, file) in sign_ins.iter().chain(&others).enumerate() {
            let link = project.join(format!("{n}.txt"));
            let is = n < sign_ins.len();
            // when somebody else (Spotlight) has just opened a file by its other name, a Mac says that one, and `open`
            // refuses: what is no sign-in opens within a few tries, and a sign-in is refused at every one
            let refused = (0..20).all(|_| {
                guard.open(&project, &link, 100).is_none() && {
                    std::thread::sleep(std::time::Duration::from_millis(if is { 0 } else { 50 }));
                    true
                }
            });
            assert_eq!((refused, guard.withholds(&link), guard.hides(&home.join(file))), (is, is, is), "{file}");
        }
        assert!(!guard.withholds(&project.join("gone.txt")) && guard.withholds(&project.join(".env")));
    }
}
