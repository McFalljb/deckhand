//! Which files hold a sign-in or another secret. Such a file is never listed, read or opened: it is refused
//! before a byte of it is read ([`crate::read::open`]).
//!
//! There is one copy of these rules, for the core and the window. They go by name and by the file's identity
//! (a hard link has another name), never by its permissions: under a umask of 077 every file is private.
//! Names match in any case, as they do on a Mac's disk.
//!
//! An agent's own folder shows only what the user writes there. The other way round, a new file of an
//! agent's would be readable until somebody lists it.

use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs::Metadata,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

/// Which thing it is, whatever its name is now. One that is made later can have the same numbers, but was born later.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub struct Id {
    /// The disk. Only a copy gets from one to another.
    pub dev: u64,
    pub ino: u64,
    /// In nanoseconds since 1970, or 0 where the disk doesn't say.
    pub born: i64,
}
#[cfg(unix)]
impl From<&Metadata> for Id {
    fn from(it: &Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        let born = it.created().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
        Self { dev: it.dev(), ino: it.ino(), born: born.map_or(0, |since| since.as_nanos() as i64) }
    }
}
impl Id {
    /// By what a sign-in's file is known. On a Mac anyone can give a file another date of birth, and no other file gets its number
    /// later: there the numbers alone say it. Linux gives a number again, and nobody can change a birth.
    fn of_sign_in(self) -> Self {
        Self { born: if cfg!(target_vendor = "apple") { 0 } else { self.born }, ..self }
    }
}
/// Nothing tells there which file one is. So where a sign-in is known, every file may be it.
#[cfg(not(unix))]
impl From<&Metadata> for Id {
    fn from(_: &Metadata) -> Self {
        Self { dev: 0, ino: 0, born: 0 }
    }
}

/// What these rules say of a file. Of two names of a file, the later one here is the stricter.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub enum SignIn {
    No,
    /// What the user wrote in an agent's own folder: a prompt, a setting. Whoever sits here may see it, and nobody else is told what it
    /// says ([`Credentials::is_an_agents`]).
    Agents,
    /// A key, or a file like `.env`. The same, and its text is kept nowhere else, too: in no crash journal
    /// ([`Credentials::is_private`]).
    Private,
    /// A folder above such a place.
    Holds,
    /// It is one, or leads to one, or is private to an agent. Nobody reads or copies it here.
    Is,
}

/// Pi's sign-ins at the top of its folder, besides `cursor-sdk*.json` and `intercom/`.
const PI_SIGN_INS: [&str; 4] = ["auth.json", "oauth.json", "mcp-auth.json", "models-store.json"];
/// Sign-in files that are one wherever they are.
pub const SIGN_INS: [&str; 5] = [".credentials.json", ".claude.json", "acp_token.json", "oauth_creds.json", "google_accounts.json"];
const ANTIGRAVITY_SIGN_IN: &str = "antigravity-acp/acp_token.json";
/// In the data folder: the key and the browsers of Web Push.
const WEB_PUSH: [&str; 2] = ["web_push_vapid.json", "web_push_subscriptions.json"];
/// A file in the data folder with one of these in its name is Deckhand's own secret.
const OWN_SECRETS: [&str; 8] = ["token", "secret", "credential", "auth", "pair", "push", "vapid", "key"];
/// Copilot's folders with nothing but secrets.
const COPILOT_SECRETS: [&str; 2] = ["mcp-oauth-config", "mcp-secrets"];

const SECRET_FOLDERS: [&str; 16] =
    ["credential", "credentials", "secret", "secrets", "token", "tokens", ".secret", ".secrets", ".ssh", ".gnupg", ".aws", ".azure", ".docker", ".kube", ".git", ".password-store"];
const SECRET_DOTFILES: [&str; 9] = [".npmrc", ".netrc", ".pypirc", ".git-credentials", ".pgpass", ".htpasswd", ".dockercfg", ".s3cfg", ".boto"];
/// In a data file a name with *token* means one. In code or a document it is about them.
const DATA_EXTENSIONS: [&str; 11] = ["", ".json", ".jsonl", ".txt", ".yaml", ".yml", ".toml", ".ini", ".env", ".conf", ".cfg"];
const KEY_EXTENSIONS: [&str; 8] = [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks", ".keychain", ".keychain-db"];
const SSH_KEYS: [&str; 4] = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];
/// Under the home folder.
const SECRET_PLACES: [&str; 7] = [".ssh", ".aws", ".gnupg", ".kube", ".docker/config.json", ".config/gh/hosts.yml", "library/keychains"];
/// How many folders' marks are remembered. Past it they are looked at each time.
const MARKS_KEPT: usize = 16_384;

/// Whose folder it is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Agent {
    Pi,
    Claude,
    Codex,
    Antigravity,
    Copilot,
}

impl Agent {
    /// Whether the user's own words are at `rel` (in lower case) in its folder. A file isn't one of the folders with them.
    fn shows(self, rel: &str, is_file: bool) -> bool {
        let (first, rest) = rel.split_once('/').unwrap_or((rel, ""));
        let (files, folders): (&[&str], &[&str]) = match self {
            Self::Pi => return !pi_hides(rel),
            Self::Claude => (&["settings.json", "settings.local.json", "claude.md", "keybindings.json"], &["agents", "skills", "commands", "output-styles", "rules", "hooks", "themes", "workflows"]),
            Self::Codex => (&["config.toml", "agents.md", "agents.override.md", "hooks.json"], &["agents", "prompts", "skills", "rules", "hooks"]),
            Self::Copilot => (&["settings.json", "copilot-instructions.md", "lsp-config.json"], &["instructions", "skills", "agents"]),
            Self::Antigravity => {
                return matches!(rel, "gemini.md" | "agents.md" | "config/skills.json") || rel.starts_with("config/skills/") || rel.starts_with("antigravity-cli/skills/");
            }
        };
        if rest.is_empty() { files.contains(&first) || (!is_file && folders.contains(&first)) } else { folders.contains(&first) }
    }

    /// The sign-in files in its folder.
    fn sign_ins(self) -> &'static [&'static str] {
        match self {
            Self::Pi => &PI_SIGN_INS,
            Self::Claude => &[".credentials.json", ".claude.json"],
            Self::Codex => &["auth.json"],
            Self::Antigravity => &[ANTIGRAVITY_SIGN_IN, "oauth_creds.json", "google_accounts.json"],
            Self::Copilot => &["config.json", "providers.json", "mcp-config.json", "permissions-config.json", "session-store.db"],
        }
    }

    /// Whether one of these files is in `dir`.
    fn has(disk: &dyn Sees, dir: &Path, names: &[&str]) -> bool {
        names.iter().any(|name| disk.file(&dir.join(name)).is_some())
    }

    /// Whether `dir`, which is said to be its folder, holds its files.
    fn marks(self, disk: &dyn Sees, dir: &Path) -> bool {
        let has = |names: &[&str]| Self::has(disk, dir, names);
        match self {
            Self::Codex => has(&["auth.json"]) || disk.is_folder(&dir.join("sessions")),
            Self::Antigravity => has(&[
                ANTIGRAVITY_SIGN_IN,
                "antigravity-acp/installation_id",
                "antigravity-cli/installation_id",
                "antigravity/installation_id", // the Antigravity editor's
            ]),
            _ => has(self.sign_ins()),
        }
    }

    /// Whether `dir`, of which nobody said anything, is its folder. `auth.json` is a common name, and would hide a project that has
    /// one: Codex's folder has more.
    fn is_told_by(self, disk: &dyn Sees, dir: &Path) -> bool {
        match self {
            Self::Claude | Self::Antigravity => self.marks(disk, dir),
            Self::Codex => Self::has(disk, dir, &["auth.json"]) && (Self::has(disk, dir, &["config.toml", "version.json"]) || disk.is_folder(&dir.join("sessions"))),
            Self::Pi | Self::Copilot => false,
        }
    }
}

/// An account's folder that the user added.
#[derive(Clone, Debug)]
pub struct Account {
    pub agent: Agent,
    pub dir: PathBuf,
    /// Taken off the list again. It is still guarded while it holds the agent's files.
    pub removed: bool,
}

/// Where the user's and the agents' folders are, as the environment and the settings have them.
#[derive(Clone, Default, Debug)]
pub struct Places {
    /// `HOME`
    pub home: Option<PathBuf>,
    /// `PI_CODING_AGENT_DIR`
    pub pi: Option<PathBuf>,
    /// `CLAUDE_CONFIG_DIR`
    pub claude: Option<PathBuf>,
    /// `CODEX_HOME`
    pub codex: Option<PathBuf>,
    /// `COPILOT_HOME`
    pub copilot: Option<PathBuf>,
    /// `XDG_CONFIG_HOME`
    pub config: Option<PathBuf>,
    /// Deckhand's data folder.
    pub data: PathBuf,
    /// Its runtime folder, wherever that was said to be.
    pub run: Option<PathBuf>,
    pub accounts: Vec<Account>,
}

/// A folder as the rules compare it: in lower case, without a slash at its end.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Home {
    dir: String,
    agent: Agent,
}

/// What the rules have to see of a disk when they are made. Links are followed.
pub trait Sees {
    fn real(&self, path: &Path) -> Option<PathBuf>;
    fn file(&self, path: &Path) -> Option<Id>;
    fn is_folder(&self, path: &Path) -> bool;
    /// What is in a folder.
    fn names(&self, folder: &Path) -> Vec<OsString>;
}
struct ThisMachine;
impl Sees for ThisMachine {
    fn real(&self, path: &Path) -> Option<PathBuf> {
        path.canonicalize().ok()
    }
    fn file(&self, path: &Path) -> Option<Id> {
        path.metadata().ok().filter(Metadata::is_file).map(|file| Id::from(&file))
    }
    fn is_folder(&self, path: &Path) -> bool {
        path.is_dir()
    }
    fn names(&self, folder: &Path) -> Vec<OsString> {
        std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.file_name()).collect()
    }
}

/// The rules for one user, as the disk was when they were made. Make them again when an account changes, and
/// for each longer piece of work: what is in a folder is looked at once.
#[derive(Default)]
pub struct Credentials {
    /// The home folder, as it is said and as it is.
    user: Vec<String>,
    /// Deckhand's data folder, the same.
    data: Vec<String>,
    /// What its terminals show, the same: `terminal::checkpoint`.
    screens: Vec<String>,
    homes: Vec<Home>,
    /// Pi's usual folder, if Pi is told to use another.
    left_by_pi: Vec<String>,
    /// Refused whole, with what is in them.
    secrets: Vec<String>,
    /// Which the sign-in files are ([`Id::of_sign_in`]).
    ids: HashSet<Id>,
    marks: Mutex<HashMap<PathBuf, Arc<[Agent]>>>,
    /// Whether the paths are this machine's: [`Credentials::on`].
    is_here: bool,
}

impl Credentials {
    pub fn new(places: &Places) -> Self {
        Self { is_here: true, ..Self::on(&ThisMachine, places) }
    }
    /// The same on a disk that somebody made up. Only an account that nobody listed isn't told there.
    pub fn on(disk: &dyn Sees, places: &Places) -> Self {
        let entries = |folder: &Path, start| entries(disk, folder, start);
        let both = |path: &Path| both(disk, path);
        let home = places.home.clone().unwrap_or_default();
        let said = |dir: &Option<PathBuf>| {
            let dir = dir.as_deref()?;
            Some(dir.strip_prefix("~").map_or_else(|_| dir.into(), |rest| home.join(rest))).filter(|dir: &PathBuf| dir.is_absolute())
        };
        let mut dirs = Vec::new();
        for (place, usual, agent) in
            [(&places.pi, ".pi/agent", Agent::Pi), (&places.claude, ".claude", Agent::Claude), (&places.codex, ".codex", Agent::Codex), (&places.copilot, ".copilot", Agent::Copilot)]
        {
            dirs.extend(said(place).map(|dir| (dir, agent)));
            dirs.push((home.join(usual), agent));
        }
        dirs.extend(said(&places.config).map(|dir| (dir.join(".copilot"), Agent::Copilot)));
        dirs.push((home.join(".gemini"), Agent::Antigravity));
        let kept = places.accounts.iter().filter(|account| !account.removed || account.agent.marks(disk, &account.dir));
        dirs.extend(kept.map(|account| (account.dir.clone(), account.agent)));

        let config = said(&places.config).unwrap_or_else(|| home.join(".config"));
        let profiles = places.data.join("antigravity/profiles");
        for (parent, start, agent) in [
            (&home, ".claude", Agent::Claude),
            (&config, "claude", Agent::Claude),
            (&home, ".gemini", Agent::Antigravity),
            (&config, "gemini", Agent::Antigravity),
            (&profiles, "", Agent::Antigravity),
        ] {
            dirs.extend(entries(parent, start).filter(|dir| agent.marks(disk, dir) || Agent::has(disk, dir, agent.sign_ins())).map(|dir| (dir, agent)));
        }
        dirs.retain(|(dir, _)| dir.is_absolute());

        let mut sign_ins: Vec<PathBuf> = dirs.iter().flat_map(|(dir, agent)| agent.sign_ins().iter().map(|name| dir.join(name))).collect();
        sign_ins.push(home.join(".claude.json"));
        sign_ins.extend(WEB_PUSH.map(|name| places.data.join(name)));
        sign_ins.retain(|file| file.is_absolute());
        // (all of these are refused by name, under a home folder that is too high to guard whole too)
        let hidden: Vec<PathBuf> = sign_ins.iter().cloned().chain([profiles]).chain(copilot_secrets(&dirs)).collect();
        // (and these too, by rules that need no list)
        for (dir, agent) in &dirs {
            match agent {
                Agent::Pi => {
                    sign_ins.extend(entries(dir, "cursor-sdk").filter(|file| file.extension().is_some_and(|end| end.eq_ignore_ascii_case("json"))));
                    sign_ins.extend(entries(&dir.join("intercom"), ""));
                }
                Agent::Claude => sign_ins.extend(entries(dir, ".claude.json.")),
                Agent::Copilot => sign_ins.extend(COPILOT_SECRETS.iter().flat_map(|name| entries(&dir.join(name), ""))),
                Agent::Codex | Agent::Antigravity => {}
            }
        }
        sign_ins.extend(entries(&home, ".claude.json."));

        let user = both(&home);
        let homes = dirs.iter().flat_map(|(dir, agent)| both(dir).into_iter().map(|dir| Home { dir, agent: *agent }));
        // one that is the home folder, or above it, would hide everything. Pi's rules hide only secrets there
        let homes = homes.filter(|home| home.agent == Agent::Pi || !is_at_or_above(&home.dir, &user)).collect();
        let ids = sign_ins.iter().filter_map(|file| disk.file(file)).map(Id::of_sign_in).collect();
        let (used, mut left_by_pi) = (said(&places.pi).map_or(vec![], |dir| both(&dir)), both(&home.join(".pi/agent")));
        if used.is_empty() || used.iter().any(|dir| left_by_pi.contains(dir)) {
            left_by_pi.clear();
        }
        Self {
            homes,
            left_by_pi,
            secrets: hidden.iter().filter(|path| path.is_absolute()).flat_map(|path| both(path)).collect(),
            ids,
            user,
            data: both(&places.data),
            screens: places.run.iter().flat_map(|run| both(&run.join("v2/screens"))).collect(),
            marks: Mutex::default(),
            is_here: false,
        }
    }

    /// Whether `path`, as it is written, is an agent's or Deckhand's sign-in, or private to an agent. A path
    /// that isn't absolute is.
    pub fn is_credential(&self, path: &Path) -> bool {
        self.is_one(None, path, false)
    }

    /// The same of something that is known to be a file.
    pub fn is_credential_file(&self, path: &Path) -> bool {
        self.is_one(None, path, true)
    }

    /// The same on a disk that somebody made up, checking unlisted agent folders there as well.
    pub fn is_credential_on(&self, disk: &dyn Sees, path: &Path) -> bool {
        self.is_one(Some(disk), path, false)
    }

    /// The same of something that is known to be a file, on a disk that somebody made up.
    pub fn is_credential_file_on(&self, disk: &dyn Sees, path: &Path) -> bool {
        self.is_one(Some(disk), path, true)
    }

    fn is_one(&self, disk: Option<&dyn Sees>, path: &Path, is_file: bool) -> bool {
        let path = clean(path);
        if !path.is_absolute() {
            return true;
        }
        let whole = lower(&path);
        let name = whole.rsplit('/').next().unwrap_or_default();
        if SIGN_INS.contains(&name) || name.starts_with(".claude.json.") || whole.ends_with("/.codex/auth.json") || whole.rsplit_once("/.pi/agent/").is_some_and(|(_, rel)| pi_hides(rel)) {
            return true;
        }
        self.secrets.iter().any(|secret| is_in_or_at(&whole, secret))
            || self.homes.iter().any(|home| under(&whole, &home.dir).is_some_and(|rel| !home.agent.shows(rel, is_file)))
            || self.is_in_marked_folder(disk, &path, &whole, is_file)
    }

    /// Whether `folder` is the user's home folder or above it: far more than a project is there.
    pub fn is_at_or_above_home(&self, folder: &Path) -> bool {
        is_at_or_above(&lower(&clean(folder)), &self.user)
    }

    /// Whether there may be such a place in this folder: an agent's own folder is one, and all above it.
    pub fn is_above_one(&self, folder: &Path) -> bool {
        let folder = lower(&clean(folder));
        self.secrets.iter().chain(self.homes.iter().map(|home| &home.dir)).any(|place| is_in_or_at(place, &folder))
    }

    /// Whether an open file is a sign-in under any name. The files are listed when the rules are made: those with
    /// a place of their own, and what is directly in the folders for nothing but secrets. A second name (a hard link)
    /// of one that is made later, or is deeper in such a folder, or is only private, such as a chat, isn't told: who can
    /// make one could read the file anyway.
    pub fn is_sign_in(&self, file: Id) -> bool {
        self.ids.contains(&file.of_sign_in())
    }

    /// Whether the file at `path` is refused: by this name, by the one a link leads to, or as another name of
    /// a sign-in. To read it, use [`crate::read::open`], which asks the open file.
    pub fn refuses(&self, path: &Path) -> bool {
        let about = path.metadata().ok();
        let is_file = about.as_ref().is_some_and(Metadata::is_file);
        self.is_one(None, path, is_file) || path.canonicalize().is_ok_and(|real| self.is_one(None, &real, is_file)) || about.is_some_and(|file| self.is_sign_in(Id::from(&file)))
    }

    /// Whether `path` is a key, a keychain or in a folder of secrets under the home folder. For what shows a
    /// file outside its project, or remembers its text. A project's `.env` isn't one.
    pub fn is_secret_place(&self, path: &Path) -> bool {
        let whole = lower(&clean(path));
        let name = whole.rsplit('/').next().unwrap_or_default();
        name == ".envrc"
            || SECRET_DOTFILES.contains(&name)
            || is_key(name)
            || whole.contains("/library/keychains/")
            || self.screens.iter().any(|screens| is_in_or_at(&whole, screens))
            // (and those of another Deckhand of this user's, whose runtime folder has the usual name)
            || format!("{whole}/").contains("/run/v2/screens/")
            || self.user.iter().filter_map(|home| under(&whole, home)).any(|rel| SECRET_PLACES.iter().any(|place| is_in_or_at(rel, place)))
    }

    /// Whether nobody remembers what a file at `path` says, or shows it to somebody else: a sign-in, a key or another secret, by its name.
    pub fn is_secret(&self, path: &Path) -> bool {
        self.is_credential(path) || self.is_secret_place(path)
    }

    /// Whether what a file says is only for whoever sits here, and kept nowhere else, such as in a crash journal: by its name, or as
    /// it is beside Deckhand's own keys. Its name can be told: a project's `.env` is one.
    pub fn is_private(&self, path: &Path) -> bool {
        let whole = lower(&clean(path));
        let name = whole.rsplit('/').next().unwrap_or_default();
        let in_data = || {
            self.data.iter().filter_map(|data| under(&whole, data)).any(|rel| ["recovery", "v2/recovery"].iter().any(|own| is_in_or_at(rel, own)) || OWN_SECRETS.iter().any(|word| name.contains(word)))
        };
        name == ".env" || name.starts_with(".env.") || name.starts_with("id_") || name.contains(".keychain") || self.is_secret_place(path) || in_data()
    }
    /// Whether it is an agent's own folder, or in one. What the user wrote there is only for whoever sits here, too.
    pub fn is_an_agents(&self, path: &Path) -> bool {
        let whole = lower(&clean(path));
        self.homes.iter().any(|home| is_in_or_at(&whole, &home.dir))
    }

    /// How secret what is at this path is by its name alone, whatever is there.
    pub fn class(&self, path: &Path) -> SignIn {
        if self.is_credential(path) { SignIn::Is } else { self.class_of_no_sign_in(path) }
    }
    /// The same on a disk that somebody made up.
    pub fn class_on(&self, disk: &dyn Sees, path: &Path) -> SignIn {
        if self.is_credential_on(disk, path) { SignIn::Is } else { self.class_of_no_sign_in(path) }
    }
    pub fn class_of_no_sign_in(&self, path: &Path) -> SignIn {
        match () {
            () if self.is_private(path) => SignIn::Private,
            () if self.is_an_agents(path) => SignIn::Agents,
            () => SignIn::No,
        }
    }

    /// An account that nobody listed is told by its files: a copy of an agent's folder in a backup.
    fn is_in_marked_folder(&self, disk: Option<&dyn Sees>, path: &Path, whole: &str, is_file: bool) -> bool {
        for dir in path.ancestors().skip(1) {
            let at = lower(dir);
            if is_at_or_above(&at, &self.user) {
                return false;
            }
            // `~/.claude.json` is in a home folder, and that is no account
            if !is_a_home(dir) && self.marks(disk, dir).iter().any(|agent| under(whole, &at).is_some_and(|rel| !agent.shows(rel, is_file))) {
                return true;
            }
        }
        false
    }

    fn marks(&self, disk: Option<&dyn Sees>, dir: &Path) -> Arc<[Agent]> {
        let Some(disk) = disk.or_else(|| self.is_here.then_some(&ThisMachine as &dyn Sees)) else {
            return Arc::from([]);
        };
        // (a panic elsewhere can't leave the map half written)
        let kept = || self.marks.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = kept().get(dir) {
            return known.clone();
        }
        // (one that is known has rules of its own: Pi's has an `auth.json` and `sessions`, too. Those are for the one that Pi uses)
        let at = lower(dir);
        let is_known = || self.homes.iter().any(|home| home.dir == at) && !self.left_by_pi.contains(&at);
        let is_one = |agent: &Agent| agent.is_told_by(disk, dir) && !(*agent == Agent::Codex && is_known());
        let found: Arc<[Agent]> = [Agent::Claude, Agent::Codex, Agent::Antigravity].into_iter().filter(is_one).collect();
        let mut kept = kept();
        if kept.len() < MARKS_KEPT {
            kept.insert(dir.into(), found.clone());
        }
        found
    }
}

/// Whether a file's name alone says that it holds a secret, whatever its extension. For what copies or searches
/// a project's files.
pub fn is_secret_name(name: &str) -> bool {
    let name = &*name.to_lowercase();
    name.starts_with(".env")
        || name.contains("secret")
        || name.contains("credential")
        || name == "auth.json"
        || SECRET_DOTFILES.contains(&name)
        || SIGN_INS.contains(&name)
        || name.starts_with(".claude.json.")
        || is_key(name)
}

/// Whether a file of this name may not be in a package that Deckhand hands on, such as a skill. Narrower than
/// [`is_secret_name`]: a document may be about secrets.
pub fn is_secret_in_package(name: &str) -> bool {
    let name = &*name.to_lowercase();
    looks_secret(name) || name.ends_with(".kdbx") || name == "credentials.json" || PI_SIGN_INS.contains(&name) || SIGN_INS.contains(&name)
}

/// Whether a path that somebody wrote, whole or not, leads to a sign-in or a key, by its names alone. For what remembers commands: any
/// word of one can be given, so a name is one only if it looks like a file's.
pub fn is_secret_path(path: &str) -> bool {
    let path = &*path.trim_end_matches(['.', '!', '?', '/']).to_lowercase();
    let name = path.rsplit('/').next().unwrap_or_default();
    let is_data = DATA_EXTENSIONS.iter().any(|end| !end.is_empty() && name.ends_with(end));
    name == ".env"
        || name == ".envrc"
        || name.starts_with(".env.")
        || SECRET_DOTFILES.contains(&name)
        || SIGN_INS.contains(&name)
        || PI_SIGN_INS.contains(&name)
        || name.starts_with(".claude.json.")
        || is_key(name)
        || name.ends_with(".env")
        || is_data && ["token", "secret", "credential"].iter().any(|word| name.contains(word))
        || SECRET_PLACES.iter().any(|place| path.starts_with(place) || path.contains(&format!("/{place}")))
}

/// Whether a folder of this name is for secrets. `.git` is one: its config may hold a token.
pub fn is_secret_folder(name: &str) -> bool {
    SECRET_FOLDERS.contains(&&*name.to_lowercase())
}

/// `name` in lower case: a credential file of some tool, a key, or a data file that is named for one.
fn looks_secret(name: &str) -> bool {
    let extension = name.rfind('.').filter(|at| *at > 0).map_or("", |at| &name[at..]);
    name == ".env"
        || name.starts_with(".env.")
        || name.starts_with("id_")
        || SECRET_DOTFILES.contains(&name)
        || [".key", ".pem", ".p12"].contains(&extension)
        || (DATA_EXTENSIONS.contains(&extension) && ["token", "secret", "credential"].iter().any(|word| name.contains(word)))
}

fn is_key(name: &str) -> bool {
    SSH_KEYS.iter().any(|key| name.starts_with(key)) || KEY_EXTENSIONS.iter().any(|end| name.ends_with(end))
}

fn pi_hides(rel: &str) -> bool {
    let (folders, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    let at_top = folders.is_empty() && (PI_SIGN_INS.contains(&name) || (name.starts_with("cursor-sdk") && name.ends_with(".json")));
    at_top || is_in_or_at(rel, "intercom") || folders.split('/').any(|part| SECRET_FOLDERS.contains(&part)) || looks_secret(name)
}

fn copilot_secrets(dirs: &[(PathBuf, Agent)]) -> impl Iterator<Item = PathBuf> {
    dirs.iter().filter(|(_, agent)| *agent == Agent::Copilot).flat_map(|(dir, _)| COPILOT_SECRETS.map(|name| dir.join(name)))
}

/// What is directly in a folder and begins with `start`, which is in lower case.
fn entries<'a>(disk: &dyn Sees, folder: &Path, start: &'a str) -> impl Iterator<Item = PathBuf> + use<'a> {
    let folder = folder.to_owned();
    disk.names(&folder).into_iter().filter(move |name| name.to_string_lossy().to_lowercase().starts_with(start)).map(move |name| folder.join(name))
}

/// `path` without `.` and `..`, by its text alone.
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if out.is_absolute() => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

fn lower(path: &Path) -> String {
    path.to_string_lossy().trim_end_matches('/').to_lowercase()
}

/// A path as it is written and as it is. What isn't there yet will be in the folder that is.
fn both(disk: &dyn Sees, path: &Path) -> Vec<String> {
    let real = path.ancestors().find_map(|there| Some(disk.real(there)?.join(path.strip_prefix(there).ok()?)));
    let mut both: Vec<String> = [Some(path), real.as_deref()].into_iter().flatten().map(|path| lower(&clean(path))).collect();
    both.retain(|path| !path.is_empty());
    both.dedup();
    both
}

fn under<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    path.strip_prefix(dir)?.strip_prefix('/').filter(|rest| !rest.is_empty())
}

fn is_in_or_at(path: &str, place: &str) -> bool {
    path == place || under(path, place).is_some()
}

fn is_at_or_above(dir: &str, homes: &[String]) -> bool {
    dir.is_empty() || homes.iter().any(|home| is_in_or_at(home, dir))
}

/// Whether `dir` is some user's home folder.
fn is_a_home(dir: &Path) -> bool {
    matches!(dir.parent().and_then(Path::to_str), Some("/Users" | "/home")) || matches!(dir.to_str(), Some("/root" | "/var/root"))
}
