//! Which files are never listed or read: credentials, as the core leaves them out of its own search
//! (`ui_search_step`, src/core/ui_search.odin; the rules are src/fsio/cred.odin's, and the files that are
//! known under any name `credential_ids`', src/core/settings_files.odin). An account's folder is told by the
//! sign-in files in it too, and where the two could differ this one hides more.

use std::{
    collections::{HashMap, HashSet},
    fs::{File, Metadata},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// `wt_secret_name` (src/core/worktrees.odin): `.env*` and names with these words, whatever the extension.
const WORDS: [&str; 2] = ["secret", "credential"];
const DOTFILES: [&str; 11] = [".npmrc", ".netrc", ".pypirc", ".git-credentials", ".pgpass", ".htpasswd", ".dockercfg", ".s3cfg", ".boto", ".envrc", "auth.json"];
const KEY_EXTENSIONS: [&str; 8] = [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks", ".keychain", ".keychain-db"];
const SSH_KEYS: [&str; 4] = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];
/// Signs of an account, wherever they are.
const SIGN_INS: [&str; 5] = [".credentials.json", ".claude.json", "acp_token.json", "oauth_creds.json", "google_accounts.json"];
/// Under the home folder.
const SECRET_PLACES: [&str; 7] = [".ssh", ".aws", ".gnupg", ".kube", ".docker/config.json", ".config/gh/hosts.yml", "library/keychains"];
/// In Deckhand's own data folder (src/core/web_push.odin).
const WEB_PUSH: [&str; 2] = ["web_push_vapid.json", "web_push_subscriptions.json"];

/// pi's folder: all of it is the user's but these.
const PI_FILES: [&str; 4] = ["auth.json", "oauth.json", "mcp-auth.json", "models-store.json"];
const SECRET_FOLDERS: [&str; 16] =
    ["credential", "credentials", "secret", "secrets", "token", "tokens", ".secret", ".secrets", ".ssh", ".gnupg", ".aws", ".azure", ".docker", ".kube", ".git", ".password-store"];
const DATA_EXTENSIONS: [&str; 10] = [".json", ".jsonl", ".txt", ".yaml", ".yml", ".toml", ".ini", ".env", ".conf", ".cfg"];

/// How the names of the files start that a replace writes beside the project's: one that is still there may
/// have the only copy of a text.
pub const BESIDE: &str = ".deckhand-replace-";

/// Antigravity's sign-in, in a profile's folder.
const ANTIGRAVITY_SIGN_IN: &str = "antigravity-acp/acp_token.json";
/// Copilot's folders that hold only secrets.
const COPILOT_SECRETS: [&str; 2] = ["mcp-oauth-config", "mcp-secrets"];

/// Whose folder it is. In all but pi's only what the user writes there is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Agent {
    Pi,
    Claude,
    Codex,
    Antigravity,
    Copilot,
}

impl Agent {
    /// Whether the user's own words may be read there. `rel` is in lower case.
    fn shows(self, rel: &str) -> bool {
        let (first, rest) = rel.split_once('/').unwrap_or((rel, ""));
        let (files, folders): (&[&str], &[&str]) = match self {
            Self::Pi => return !pi_hides(rel),
            Self::Claude => (&["settings.json", "settings.local.json", "claude.md", "keybindings.json"], &["agents", "skills", "commands", "output-styles", "rules", "hooks", "themes", "workflows"]),
            Self::Codex => (&["config.toml", "agents.md", "agents.override.md", "hooks.json"], &["prompts", "skills", "rules", "hooks"]),
            Self::Copilot => (&["settings.json", "copilot-instructions.md", "lsp-config.json"], &["instructions", "skills", "agents"]),
            Self::Antigravity => return matches!(rel, "gemini.md" | "agents.md" | "config/skills.json") || rel.starts_with("config/skills/") || rel.starts_with("antigravity-cli/skills/"),
        };
        if rest.is_empty() { files.contains(&first) } else { folders.contains(&first) }
    }

    /// The sign-in files in its folder.
    fn sign_ins(self) -> &'static [&'static str] {
        match self {
            Self::Pi => &PI_FILES,
            Self::Claude => &[".credentials.json", ".claude.json"],
            Self::Codex => &["auth.json"],
            Self::Antigravity => &[ANTIGRAVITY_SIGN_IN, "oauth_creds.json", "google_accounts.json"],
            Self::Copilot => &["config.json", "providers.json", "mcp-config.json", "permissions-config.json", "session-store.db"],
        }
    }

    /// Whether its files are in `dir`: an account that was taken from the list is one as long as they are
    /// (`folder_account_dirs`, src/core/claude_accounts.odin; `agy_profile_dirs`, src/core/agy_accounts.odin).
    fn marks(self, dir: &Path) -> bool {
        let has = |names: &[&str]| names.iter().any(|name| dir.join(name).is_file());
        match self {
            Self::Codex => has(&["auth.json"]) || dir.join("sessions").is_dir(),
            Self::Antigravity => has(&[ANTIGRAVITY_SIGN_IN, "antigravity-acp/installation_id", "antigravity-cli/installation_id", "antigravity/installation_id"]),
            _ => has(self.sign_ins()),
        }
    }
}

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

fn pi_hides(rel: &str) -> bool {
    let mut parts: Vec<&str> = rel.split('/').collect();
    let name = parts.pop().unwrap_or_default();
    let top = parts.is_empty() && (PI_FILES.contains(&name) || (name.starts_with("cursor-sdk") && name.ends_with(".json")));
    let extension = name.rfind('.').filter(|at| *at > 0).map_or("", |at| &name[at..]);
    let data = extension.is_empty() || DATA_EXTENSIONS.contains(&extension);
    top || rel == "intercom" || rel.starts_with("intercom/") || parts.iter().any(|part| SECRET_FOLDERS.contains(part)) || name.starts_with("id_") || (data && name.contains("token"))
}

/// Whether a file's name alone says that it holds a secret.
pub fn is_secret_name(path: &Path) -> bool {
    path.file_name().is_some_and(|name| names_secret(&name.to_string_lossy().to_lowercase()))
}

/// The same of a name in lower case.
fn names_secret(name: &str) -> bool {
    name.starts_with(".env")
        || WORDS.iter().any(|word| name.contains(word))
        || DOTFILES.contains(&name)
        || SIGN_INS.contains(&name)
        || name.starts_with(".claude.json.")
        || SSH_KEYS.iter().any(|key| name.starts_with(key))
        || KEY_EXTENSIONS.iter().any(|extension| name.ends_with(extension))
}

/// A folder, in lower case: the Mac's disk takes any case for the same file.
#[derive(Clone, Debug)]
struct Home {
    dir: String,
    agent: Agent,
}

fn under<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    path.strip_prefix(dir)?.strip_prefix('/')
}

fn lower(path: &Path) -> Option<String> {
    Some(path.to_str()?.trim_end_matches('/').to_lowercase())
}

/// Where the user's own folder is and what says where the agents' are, as the app's environment has them.
#[derive(Clone, Default, Debug)]
pub struct Places {
    /// `HOME`
    pub home: Option<String>,
    /// `PI_CODING_AGENT_DIR`
    pub pi: Option<String>,
    /// `CLAUDE_CONFIG_DIR`
    pub claude: Option<String>,
    /// `CODEX_HOME`
    pub codex: Option<String>,
    /// `COPILOT_HOME`
    pub copilot: Option<String>,
    /// `XDG_CONFIG_HOME`
    pub config: Option<String>,
    /// Deckhand's data folder.
    pub data: PathBuf,
    /// The folders of the accounts the user added, and whether each was taken from the list again.
    pub claude_accounts: Vec<(PathBuf, bool)>,
    pub codex_accounts: Vec<(PathBuf, bool)>,
    pub antigravity_accounts: Vec<(PathBuf, bool)>,
}

/// What is in `folder` under a name that starts so, whatever it is.
fn entries(folder: &Path, start: &str) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.filter(|entry| entry.file_name().to_str().is_some_and(|name| name.starts_with(start))).map(|entry| entry.path()).collect()
}

pub struct Guard {
    /// The home folder as it is said and as it is.
    user: Vec<String>,
    homes: Vec<Home>,
    /// Hidden whole, with all that is in them if they are folders.
    secrets: Vec<String>,
    /// The sign-in files themselves: one may have another name too (a hard link).
    ids: HashSet<(u64, u64)>,
    /// By folder: the agents' folders it is in, by the sign-in files that are in those.
    marked: Mutex<HashMap<PathBuf, Arc<[Home]>>>,
}

impl Guard {
    pub fn new(places: &Places) -> Self {
        let user = PathBuf::from(places.home.clone().unwrap_or_default());
        let folder = |said: &Option<String>| {
            let said = said.as_deref()?;
            Some(said.strip_prefix("~/").map_or_else(|| said.into(), |rest| user.join(rest))).filter(|dir: &PathBuf| dir.is_absolute())
        };
        let mut dirs = vec![(pi_dir(&user, places.pi.as_deref()), Agent::Pi)];
        for (said, usual, agent) in [(&places.claude, ".claude", Agent::Claude), (&places.codex, ".codex", Agent::Codex), (&places.copilot, ".copilot", Agent::Copilot)] {
            dirs.extend(folder(said).map(|dir| (dir, agent)));
            dirs.push((user.join(usual), agent));
        }
        dirs.extend(folder(&places.config).map(|dir| (dir.join(".copilot"), Agent::Copilot)));
        dirs.push((user.join(".gemini"), Agent::Antigravity));
        for (accounts, agent) in [(&places.claude_accounts, Agent::Claude), (&places.codex_accounts, Agent::Codex), (&places.antigravity_accounts, Agent::Antigravity)] {
            dirs.extend(accounts.iter().filter(|(dir, removed)| dir.is_absolute() && (!removed || agent.marks(dir))).map(|(dir, _)| (dir.clone(), agent)));
        }
        // and those the core finds by itself, which hold a sign-in
        let config = folder(&places.config).unwrap_or_else(|| user.join(".config"));
        let profiles = places.data.join("antigravity/profiles");
        let found = [
            (&user, ".claude", Agent::Claude),
            (&config, "claude", Agent::Claude),
            (&user, ".gemini", Agent::Antigravity),
            (&config, "gemini", Agent::Antigravity),
            (&profiles, "", Agent::Antigravity),
        ];
        for (parent, start, agent) in found {
            dirs.extend(entries(parent, start).into_iter().filter(|dir| agent.sign_ins().iter().any(|name| dir.join(name).is_file())).map(|dir| (dir, agent)));
        }

        let both =
            |path: &Path| -> Vec<String> { [Some(path.to_path_buf()), path.canonicalize().ok()].into_iter().flatten().filter_map(|path| lower(&path)).filter(|path| !path.is_empty()).collect() };
        let mut sign_ins: Vec<PathBuf> = dirs.iter().flat_map(|(dir, agent)| agent.sign_ins().iter().map(|name| dir.join(name))).collect();
        sign_ins.push(user.join(".claude.json"));
        sign_ins.extend(WEB_PUSH.map(|name| places.data.join(name)));
        for (dir, _) in dirs.iter().filter(|(_, agent)| *agent == Agent::Pi) {
            sign_ins.extend(entries(dir, "cursor-sdk").into_iter().filter(|file| file.extension().is_some_and(|end| end == "json")));
            sign_ins.extend(entries(&dir.join("intercom"), ""));
        }
        let ids = sign_ins.iter().filter_map(|file| std::fs::metadata(file).ok().filter(Metadata::is_file).and_then(|file| id_of(&file))).collect();
        let user = both(&user);
        // (one that is the home folder, or above it, would hide everything, but for pi's: there only secrets are)
        let homes = dirs.iter().flat_map(|(dir, agent)| both(dir).into_iter().map(|dir| Home { dir, agent: *agent }));
        let homes = homes.filter(|home| home.agent == Agent::Pi || !is_at_or_above(&home.dir, &user)).collect();
        let copilots = dirs.iter().filter(|(_, agent)| *agent == Agent::Copilot);
        let copilots = copilots.flat_map(|(dir, agent)| agent.sign_ins().iter().chain(&COPILOT_SECRETS).map(|name| dir.join(name)));
        let secrets = WEB_PUSH.iter().map(|name| places.data.join(name)).chain([profiles]).chain(copilots).flat_map(|path| both(&path)).collect();
        Self { secrets, user, homes, ids, marked: Mutex::default() }
    }

    /// Whether a project can be there: not the whole disk, the home folder or what is above it, nor in a
    /// place for secrets.
    pub fn refuses_root(&self, root: &Path) -> bool {
        let Some(path) = lower(root) else { return true };
        !root.is_absolute() || is_at_or_above(&path, &self.user) || self.is_secret_place(&path) || path.split('/').any(|part| part == ".git")
    }

    /// Whether the file at `path`, which no link is a part of, is hidden.
    pub fn hides(&self, path: &Path) -> bool {
        if cfg!(not(unix)) {
            return true; // the rules are of paths with `/`, and nothing tells which file an open one is
        }
        let (Some(whole), Some(dir)) = (lower(path), path.parent()) else { return true };
        let name = whole.rsplit('/').next().unwrap_or_default();
        if names_secret(name)
            || name.starts_with(BESIDE)
            || whole.split('/').any(|part| part == ".git")
            || self.is_secret_place(&whole)
            || self.secrets.iter().any(|secret| whole == *secret || under(&whole, secret).is_some())
        {
            return true;
        }
        let hidden_in = |home: &Home| under(&whole, &home.dir).is_some_and(|rel| !home.agent.shows(rel));
        self.homes.iter().any(hidden_in) || self.marked_above(dir).iter().any(hidden_in)
    }

    /// Whether nothing of the file at `path` may be shown: by that name, by the one a link of it leads to, or
    /// as another name of a sign-in file. `path` has no dots in it.
    pub fn withholds(&self, path: &Path) -> bool {
        self.hides(path) || path.canonicalize().is_ok_and(|real| self.hides(&real)) || path.metadata().is_ok_and(|file| self.is_sign_in(&file))
    }

    /// Whether an open file is one of the sign-in files under another name.
    pub fn is_sign_in(&self, file: &Metadata) -> bool {
        id_of(file).is_some_and(|id| self.ids.contains(&id))
    }

    /// Opens the file that `path` is, or that a link there leads to, to read it, and says where it is. `None`
    /// for one that is hidden by either name, is a sign-in file, is larger than `most` or is no file.
    pub fn open_linked(&self, path: &Path, most: u64) -> Option<(File, PathBuf)> {
        let real = path.canonicalize().ok().filter(|_| !self.hides(path))?;
        let file = open_as_it_is(&real)?;
        let about = file.metadata().ok()?;
        // (it may have been swapped for another since)
        let real = path_of(&file)?;
        (about.is_file() && about.len() <= most && !self.is_sign_in(&about) && !self.hides(&real)).then_some((file, real))
    }

    fn is_secret_place(&self, path: &str) -> bool {
        self.user.iter().filter_map(|home| under(path, home)).any(|rel| SECRET_PLACES.iter().any(|place| rel == *place || under(rel, place).is_some())) || path.contains("/library/keychains/")
    }

    /// The agents' folders that `dir` is or is in, told by what is in them. Each folder is asked once.
    fn marked_above(&self, dir: &Path) -> Arc<[Home]> {
        if let Some(known) = self.marked.lock().expect("no holder panics").get(dir) {
            return known.clone();
        }
        let own = lower(dir).unwrap_or_default();
        let mut found = Vec::new();
        if !is_at_or_above(&own, &self.user) && !matches!(dir.parent().and_then(Path::to_str), None | Some("/Users" | "/home")) {
            found.extend(dir.parent().map(|parent| self.marked_above(parent)).iter().flat_map(|above| above.iter().cloned()));
            let has = |names: &[&str]| names.iter().any(|name| dir.join(name).is_file());
            let agent = if Agent::Claude.marks(dir) {
                Some(Agent::Claude)
            } else if has(&["auth.json"]) && (has(&["config.toml", "version.json"]) || dir.join("sessions").is_dir()) {
                Some(Agent::Codex)
            } else if Agent::Antigravity.marks(dir) {
                Some(Agent::Antigravity)
            } else {
                None
            };
            // pi's own folder has an auth.json too, and rules of its own
            found.extend(agent.filter(|_| !self.homes.iter().any(|home| home.dir == own)).map(|agent| Home { dir: own, agent }));
        }
        let found: Arc<[Home]> = found.into();
        self.marked.lock().expect("no holder panics").insert(dir.into(), found.clone());
        found
    }

    /// Opens a file of `root` to read it: never through a link, and not what is hidden, whatever was
    /// swapped for it since it was listed. `None` too for one that is larger than `most` or no file.
    pub fn open(&self, root: &Path, path: &Path, most: u64) -> Option<File> {
        let file = open_as_it_is(path)?;
        let about = file.metadata().ok()?;
        if !about.is_file() || about.len() > most || self.is_sign_in(&about) {
            return None;
        }
        let real = path_of(&file)?;
        // (of a file with two names a Mac may say the other, when somebody else has just opened that)
        let is_there = real == path || (names_of(&about) > 1 && real.starts_with(root) && !self.hides(&real));
        (path.starts_with(root) && is_there).then_some(file)
    }
}

fn is_at_or_above(dir: &str, homes: &[String]) -> bool {
    dir.is_empty() || homes.iter().any(|home| home == dir || under(home, dir).is_some())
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

#[cfg(unix)]
fn names_of(file: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt as _;
    file.nlink()
}

#[cfg(not(unix))]
fn names_of(_: &Metadata) -> u64 {
    1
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

#[cfg(not(unix))]
fn open_as_it_is(_: &Path) -> Option<File> {
    None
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
#[cfg(target_os = "macos")]
fn path_of(file: &File) -> Option<PathBuf> {
    use std::os::{fd::AsRawFd as _, unix::ffi::OsStringExt as _};
    let mut path = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: F_GETPATH writes at most PATH_MAX bytes, a NUL among them, and `file` is open throughout.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, path.as_mut_ptr()) } < 0 {
        return None;
    }
    path.truncate(path.iter().position(|byte| *byte == 0)?);
    Some(std::ffi::OsString::from_vec(path).into())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn path_of(file: &File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd as _;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
}

#[cfg(not(unix))]
fn path_of(_: &File) -> Option<PathBuf> {
    None
}

#[cfg(all(test, unix))] // (elsewhere everything is hidden)
mod tests {
    use super::*;

    fn guard(home: &Path, codex: Option<&str>) -> Guard {
        Guard::new(&Places { home: home.to_str().map(Into::into), codex: codex.map(Into::into), data: home.join("data"), ..Default::default() })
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
        for root in ["", "/", "/Users", "/Users/me", "/users/ME", "/Users/me/.ssh", "/p/.git", "rel"] {
            assert!(guard.refuses_root(Path::new(root)), "{root}");
        }
        assert!(!guard.refuses_root(Path::new("/Users/me/code")) && !guard.refuses_root(Path::new("/p")));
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
        for name in ["hard.txt", "soft.txt", "ssh/notes", "by/b.txt", "gone", "."] {
            assert!(!opens(name), "{name}");
        }
        assert!(guard.open(&project, &project.join("a.txt"), 3).is_none(), "larger than was asked for");
        // one that may be a link is where that leads, and what is hidden there stays so
        let leads = |name: &str| guard.open_linked(&project.join(name), 1 << 20).map(|(_, at)| at);
        std::fs::write(project.join(".env"), "KEY=1").unwrap();
        std::os::unix::fs::symlink(project.join(".env"), project.join("env.txt")).unwrap();
        assert_eq!((leads("a.txt"), leads("soft.txt"), leads("empty")), (Some(project.join("a.txt")), Some(project.join("a.txt")), Some(project.join("empty"))));
        for name in ["hard.txt", "ssh/notes", ".env", "env.txt", "gone", "."] {
            assert_eq!(leads(name), None, "{name}");
        }
        assert!(guard.open_linked(&project.join("a.txt"), 3).is_none());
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
        let by_hand = |agent: &str| vec![(home.join(format!("{agent}-by-hand")), false)];
        let guard = Guard::new(&Places {
            home: home.to_str().map(Into::into),
            codex: home.join("codex-elsewhere").to_str().map(Into::into),
            data: home.join("data"),
            claude_accounts: by_hand("claude"),
            codex_accounts: by_hand("codex"),
            antigravity_accounts: by_hand("antigravity"),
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
