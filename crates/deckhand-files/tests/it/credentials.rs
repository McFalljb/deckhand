//! Which files are refused, and that they are before a byte is read.

use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

use deckhand_files::{
    credentials::{Account, Agent, Credentials, Places, is_secret_folder, is_secret_in_package, is_secret_name},
    read::{Links, Of, Over, ReadError, open},
    save::{Saved, look, save},
};

struct World {
    _dir: tempfile::TempDir,
    home: PathBuf,
    data: PathBuf,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (home, data) = (root.join("home"), root.join("data"));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&data).unwrap();
    World { _dir: dir, home, data }
}

impl World {
    fn places(&self) -> Places {
        Places { home: Some(self.home.clone()), data: self.data.clone(), ..Places::default() }
    }

    fn write(&self, name: &str) -> PathBuf {
        let path = name.strip_prefix("@data/").map_or_else(|| self.home.join(name.strip_prefix("~/").unwrap_or(name)), |rest| self.data.join("antigravity").join(rest));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "the text").unwrap();
        path
    }
}

/// Tells whether anything reads the file at a path, by whatever name.
#[cfg(target_os = "linux")]
struct Reads(std::os::fd::OwnedFd);

#[cfg(target_os = "linux")]
impl Reads {
    fn of(path: &Path) -> Self {
        use rustix::fs::inotify::{CreateFlags, WatchFlags, add_watch, init};
        let watch = init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).unwrap();
        add_watch(&watch, path, WatchFlags::ACCESS).unwrap();
        Self(watch)
    }

    fn check(&self, wanted: bool) {
        assert_eq!(rustix::io::read(&self.0, &mut [0; 4096][..]).is_ok(), wanted, "whether it was read");
    }
}

/// (Only Linux says it. The code is the same on a Mac.)
#[cfg(not(target_os = "linux"))]
struct Reads;

#[cfg(not(target_os = "linux"))]
impl Reads {
    fn of(_: &Path) -> Self {
        Self
    }

    fn check(&self, _: bool) {}
}

/// Whether the file is refused, which has to be before a byte of it is read.
fn refused(path: &Path, credentials: &Credentials) -> bool {
    let reads = Reads::of(path);
    match open(path, Links::Follow, Of::Anyone(credentials)) {
        Err(ReadError::Credential) => {
            reads.check(false);
            true
        }
        Ok(mut file) => {
            reads.check(false);
            assert_eq!(file.read(100, Over::Refuse).unwrap().bytes, b"the text");
            reads.check(true);
            false
        }
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

#[test]
fn every_recorded_path_gets_its_verdict() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../../../tests/credential-paths/cases.json")).unwrap();
    let world = world();
    for file in cases["files"].as_array().unwrap() {
        world.write(file.as_str().unwrap());
    }
    let credentials = Credentials::new(&world.places());
    let mut verdicts = [0, 0];
    for case in cases["cases"].as_array().unwrap() {
        let (name, want) = (case["path"].as_str().unwrap(), case["credential"].as_bool().unwrap());
        let path = name.strip_prefix("@data/").map_or_else(|| world.home.join(&name[2..]), |rest| world.data.join("antigravity").join(rest));
        assert_eq!(credentials.is_credential(&path), want, "{name}");
        // twice: what was remembered of its folders says the same
        assert_eq!(credentials.refuses(&path), want, "{name}");
        verdicts[usize::from(want)] += 1;
    }
    assert_eq!(verdicts, [18, 33], "harmless, credentials");

    // and the same of the files themselves, one at a time: making one can make its folder an agent's
    for case in cases["cases"].as_array().unwrap() {
        let (name, want) = (case["path"].as_str().unwrap(), case["credential"].as_bool().unwrap());
        let path = world.write(name);
        assert_eq!(refused(&path, &credentials), want, "{name}");
    }
}

/// A chat is in a folder that is refused whole to everyone else, so it has guards of its own.
#[test]
fn a_chat_is_read_only_in_its_folder_and_never_a_sign_in() {
    let world = world();
    let (chat, sign_in) = (world.write(".claude/projects/p/a.jsonl"), world.write(".claude/.credentials.json"));
    let outside = world.write("outside/b.jsonl");
    let root = world.home.join(".claude/projects");
    fs::hard_link(&sign_in, root.join("p/linked.jsonl")).unwrap();
    symlink(world.home.join("outside"), root.join("away")).unwrap();
    symlink(&sign_in, root.join("p/link.jsonl")).unwrap();
    fs::create_dir(world.home.join(".claude/projects-2")).unwrap();
    fs::write(world.home.join(".claude/projects-2/c.jsonl"), "x").unwrap();
    let credentials = Credentials::new(&world.places());
    let of = Of::Chat { root: &root, credentials: &credentials };
    assert!(refused(&chat, &credentials), "it is private to everyone else");

    let reads = [&chat, &sign_in, &outside].map(|path| Reads::of(path));
    for links in [Links::Follow, Links::Refuse] {
        assert!(matches!(open(&root.join("p/linked.jsonl"), links, of), Err(ReadError::Credential)));
        assert!(matches!(open(&root.join("away/b.jsonl"), links, of), Err(ReadError::Elsewhere)));
        assert!(matches!(open(&root.join("../projects-2/c.jsonl"), links, of), Err(ReadError::Elsewhere)));
    }
    assert!(matches!(open(&root.join("p/link.jsonl"), Links::Refuse, of), Err(ReadError::Link)));
    assert!(matches!(open(&root.join("p/link.jsonl"), Links::Follow, of), Err(ReadError::Credential)));
    // nor is one that is too large, before a byte of it is read
    assert!(matches!(open(&chat, Links::Refuse, of).unwrap().read(7, Over::Refuse), Err(ReadError::TooLarge)));
    reads.iter().for_each(|reads| reads.check(false));
    assert_eq!(open(&chat, Links::Refuse, of).unwrap().read(8, Over::Refuse).unwrap().bytes, b"the text");
    reads[0].check(true);
}

/// Whoever remembers a text gets none that is a secret by any of its names, and none from outside of the folder that they name.
#[test]
fn what_is_remembered_is_no_secret_and_right_in_its_folder() {
    let world = world();
    let agents = world.home.join("site/.deckhand/agents");
    let (own, sibling, below) = (world.write("site/.deckhand/agents/a.md"), world.write("site/.deckhand/agents/stash"), world.write("site/.deckhand/agents/more/b.md"));
    let (beside, key, sign_in) = (world.write("site/.deckhand/agents-2/c.md"), world.write(".ssh/id_rsa"), world.write(".codex/auth.json"));
    let own_key = world.write("site/.deckhand/agents/deploy.pem");
    let link = |to: &Path, name: &str| {
        symlink(to, agents.join(name)).unwrap();
        agents.join(name)
    };
    let (to_sibling, to_key, to_sign_in) = (link(&sibling, "sibling.md"), link(&key, "key.md"), link(&sign_in, "sign-in.md"));
    let secret_name = link(&sibling, "old.pem");
    let by_a_folder = link(beside.parent().unwrap(), "away").join("c.md");
    let hard = agents.join("hard.md");
    fs::hard_link(&sign_in, &hard).unwrap();
    let credentials = Credentials::new(&world.places());
    let of = |within| Of::Remembered { within, credentials: &credentials };

    let reads = [&own, &sibling, &below, &beside, &key, &sign_in, &own_key].map(|path| Reads::of(path));
    let why = |path: &Path, links, within| open(path, links, of(within)).unwrap_err();
    for path in [&to_sibling, &to_key, &to_sign_in] {
        assert!(matches!(why(path, Links::Refuse, Some(&agents)), ReadError::Link), "{}", path.display());
    }
    for path in [&below, &beside, &by_a_folder, &agents.join("more/../../agents-2/c.md")] {
        assert!(matches!(why(path, Links::Refuse, Some(&agents)), ReadError::Elsewhere), "{}", path.display());
    }
    // By the name that is given, by the one that it leads to, and by which file it is.
    for within in [Some(&*agents), None] {
        assert!([&own_key, &key, &hard].iter().all(|path| matches!(why(path, Links::Refuse, within), ReadError::Credential)));
        assert!([&to_key, &to_sign_in, &secret_name].iter().all(|path| matches!(why(path, Links::Follow, within), ReadError::Credential)));
    }
    // (as large as it is, that isn't what is said of it, since nobody looked)
    assert!(matches!(open(&own, Links::Refuse, of(Some(&agents))).unwrap().read(7, Over::Refuse), Err(ReadError::TooLarge)));
    reads.iter().for_each(|reads| reads.check(false));
    assert_eq!(open(&own, Links::Refuse, of(Some(&agents))).unwrap().read(8, Over::Refuse).unwrap().bytes, b"the text");
    assert_eq!(open(&to_sibling, Links::Follow, of(None)).unwrap().read(8, Over::Refuse).unwrap().bytes, b"the text", "where links may be");
    reads[..2].iter().for_each(|reads| reads.check(true));
}

#[test]
fn each_agents_folder_shows_only_what_the_user_writes_there() {
    let world = world();
    world.write("misc/claude-backup/.credentials.json");
    world.write(".gemini/config/skills/nested/antigravity-acp/installation_id");
    let credentials = Credentials::new(&world.places());
    for (name, want) in [
        (".pi/agent/cursor-sdk-1.json", true),
        (".pi/agent/intercom/state.json", true),
        (".copilot/settings.json", false),
        (".copilot/copilot-instructions.md", false),
        (".copilot/lsp-config.json", false),
        (".copilot/skills/a/SKILL.md", false),
        (".copilot/config.json", true),
        (".copilot/providers.json", true),
        (".copilot/mcp-config.json", true),
        (".copilot/permissions-config.json", true),
        (".copilot/session-store.db", true),
        (".copilot/session-state/id/events.jsonl", true),
        (".COPILOT/MCP-CONFIG.JSON", true),
        (".claude/settings.local.json", false),
        (".claude/projects/p/s.jsonl", true),
        (".codex/hooks.json", false),
        (".codex/AGENTS.override.md", false),
        (".codex/version.json", true),
        // (Codex keeps its own subagents there, as TOML)
        (".codex/agents/helper.toml", false),
        (".codex/agents.toml", true),
        ("misc/claude-backup/settings.local.json", false),
        ("misc/claude-backup/CLAUDE.md", false),
        ("misc/claude-backup/projects/p/s.jsonl", true),
        ("misc/claude-backup/unknown.json", true),
        (".gemini/GEMINI.md", false),
        (".gemini/config/skills/nested/antigravity-acp/settings.json", true),
        ("proj/README.md", false),
        // the dots of a path don't lead around the rules
        ("proj/../.codex/auth.json", true),
        (".claude/skills/../history.jsonl", true),
    ] {
        assert_eq!(credentials.is_credential(&world.home.join(name)), want, "{name}");
    }
    for name in ["web_push_vapid.json", "web_push_subscriptions.json", "WEB_PUSH_VAPID.JSON", "antigravity/profiles/work/GEMINI.md"] {
        assert!(credentials.is_credential(&world.data.join(name)), "{name}");
    }
    assert!(!credentials.is_credential(&world.data.join("state.json")));
    assert!(credentials.is_credential(Path::new("a/relative.txt")) && credentials.is_credential(Path::new("")));
}

#[test]
fn a_sign_in_is_refused_under_any_name() {
    let world = world();
    let names = [
        ".pi/agent/auth.json",
        ".pi/agent/cursor-sdk-2.json",
        ".pi/agent/Cursor-SDK-3.json",
        ".pi/agent/cursor-sdk-4.JSON",
        ".pi/agent/intercom/anything",
        "pi-elsewhere/auth.json",
        ".claude.json",
        ".claude.json.backup",
        ".claude/.claude.json.backup.1",
        ".Claude-Home/.credentials.json",
        ".claude/.credentials.json",
        ".claude-work/.claude.json",
        ".config/claude-home/.credentials.json",
        ".codex/auth.json",
        "codex-elsewhere/auth.json",
        "codex-by-hand/auth.json",
        ".gemini-work/antigravity-acp/acp_token.json",
        ".copilot/config.json",
        ".copilot/session-store.db",
        ".copilot/mcp-secrets/tok",
        ".copilot/mcp-oauth-config/oauth.json",
        "../data/web_push_vapid.json",
        "../data/antigravity/profiles/work/antigravity-acp/acp_token.json",
        ".gemini/oauth_creds.json",
        ".gemini-home/google_accounts.json",
    ];
    let harmless = [".pi/agent/settings.json", ".codex/config.toml", ".claude/settings.json"];
    fs::create_dir_all(world.home.join("proj")).unwrap();
    for (n, name) in names.iter().chain(&harmless).enumerate() {
        let file = world.write(name);
        fs::hard_link(&file, world.home.join(format!("proj/hard-{n}.txt"))).unwrap();
        symlink(&file, world.home.join(format!("proj/link-{n}.txt"))).unwrap();
    }
    let by_hand = Account { agent: Agent::Codex, dir: world.home.join("codex-by-hand"), removed: false };
    let credentials = Credentials::new(&Places { pi: Some("~/pi-elsewhere".into()), codex: Some("~/codex-elsewhere".into()), accounts: vec![by_hand], ..world.places() });
    for (n, name) in names.iter().chain(&harmless).enumerate() {
        for kind in ["hard", "link"] {
            let path = world.home.join(format!("proj/{kind}-{n}.txt"));
            let want = n < names.len();
            assert_eq!(credentials.refuses(&path), want, "{kind} {name}");
            assert_eq!(refused(&path, &credentials), want, "{kind} {name}");
        }
    }
    assert!(!credentials.refuses(&world.home.join("proj/gone.txt")));
}

#[test]
fn a_file_swapped_for_a_link_to_a_sign_in_is_refused_by_what_was_opened() {
    let world = world();
    let secret = world.write(".codex/sessions/s.jsonl");
    let credentials = Credentials::new(&world.places());
    let path = world.write("proj/notes.txt");
    assert!(!refused(&path, &credentials));
    fs::remove_file(&path).unwrap();
    symlink(secret, &path).unwrap();
    assert!(!credentials.is_credential(&path) && refused(&path, &credentials));
}

#[test]
fn an_accounts_folder_that_is_the_home_folder_hides_its_secrets_and_nothing_else() {
    let world = world();
    let home = Some(world.home.clone());
    let credentials = Credentials::new(&Places { copilot: home.clone(), codex: home.clone(), claude: home, ..world.places() });
    for (name, want) in [("mcp-config.json", true), ("mcp-oauth-config/t.json", true), ("MCP-SECRETS/k.json", true), ("auth.json", true), ("proj/README.md", false), ("proj/auth.json", false)] {
        assert_eq!(credentials.is_credential(&world.home.join(name)), want, "{name}");
    }
}

#[test]
fn a_removed_account_is_guarded_while_it_holds_the_agents_files() {
    let world = world();
    world.write("held/sessions/s.jsonl");
    world.write("given-back/notes.md");
    let account = |name: &str| Account { agent: Agent::Codex, dir: world.home.join(name), removed: true };
    let credentials = Credentials::new(&Places { accounts: vec![account("held"), account("given-back")], ..world.places() });
    assert!(credentials.is_credential(&world.home.join("held/history.jsonl")));
    assert!(!credentials.is_credential(&world.home.join("given-back/notes.md")));
}

#[test]
fn a_home_folder_behind_a_link_is_guarded_by_both_names() {
    let world = world();
    let link = world.home.with_file_name("link");
    symlink(&world.home, &link).unwrap();
    world.write(".codex/history.jsonl");
    world.write(".ssh/config");
    let credentials = Credentials::new(&Places { home: Some(link.clone()), ..world.places() });
    for home in [&link, &world.home] {
        assert!(credentials.is_credential(&home.join(".codex/history.jsonl")));
        assert!(credentials.is_secret_place(&home.join(".ssh/config")));
    }
}

#[test]
fn a_folder_behind_a_link_is_guarded_before_anything_is_in_it() {
    let world = world();
    let (home, data) = (world.home.with_file_name("link"), world.home.with_file_name("link-data"));
    symlink(&world.home, &home).unwrap();
    symlink(&world.data, &data).unwrap();
    let credentials = Credentials::new(&Places { home: Some(home.clone()), data: data.clone(), ..Places::default() });
    for name in [".pi/agent/auth.json", ".copilot/config.json", ".codex/sessions/s.jsonl", "../data/web_push_vapid.json", "@data/profiles/new/GEMINI.md"] {
        let real = world.write(name);
        let link = real.strip_prefix(&world.data).map_or_else(|_| home.join(name), |rest| data.join(rest));
        fs::remove_file(world.home.join("again")).unwrap_or_default();
        symlink(&real, world.home.join("again")).unwrap();
        for path in [&real, &link, &world.home.join("again")] {
            assert!(refused(path, &credentials), "{}", path.display());
        }
    }
}

#[test]
fn keys_and_the_home_folders_secrets_are_told_by_their_place_and_name() {
    let world = world();
    let credentials = Credentials::new(&world.places());
    for (name, want) in [
        ("proj/main.rs", false),
        ("proj/.env", false),
        (".docker/other.json", false),
        (".config/gh/config.yml", false),
        ("proj/.envrc", true),
        ("proj/.NETRC", true),
        ("proj/id_rsa", true),
        ("proj/ID_ED25519", true),
        ("proj/tls.KEY", true),
        ("proj/app.keystore", true),
        ("proj/login.keychain-db", true),
        (".ssh", true),
        (".ssh/config", true),
        (".aws/credentials", true),
        (".gnupg/secring.gpg", true),
        (".kube/config", true),
        (".docker/config.json", true),
        (".config/gh/hosts.yml", true),
        ("Library/Keychains/login.db", true),
        // what terminals show, wherever the run folder is
        (".local/state/deckhand/run/v2/screens", true),
        ("data/run/v2/screens/12.tried", true),
        ("proj/v2/screens/12", false),
    ] {
        assert_eq!(credentials.is_secret_place(&world.home.join(name)), want, "{name}");
    }
    assert!(credentials.is_secret_place(Path::new("/Users/alice/Library/Keychains/login.db")));
    // `serve --run`: it can have any name, and be a link.
    let runtime = world.home.with_file_name("runtime");
    fs::create_dir_all(runtime.join("v2/screens")).unwrap();
    symlink(&runtime, world.home.join("link")).unwrap();
    let credentials = Credentials::new(&Places { run: Some(world.home.join("link")), ..world.places() });
    for (name, want) in [("v2/screens", true), ("v2/screens/12", true), ("v2/screens/12.tried", true), ("v2/core.log", false), ("v2/screens-of-mine", false)] {
        assert_eq!([&runtime, &world.home.join("link")].map(|run| credentials.is_secret_place(&run.join(name))), [want; 2], "{name}");
    }
}

#[test]
fn names_alone_tell_a_secret_in_a_project_and_in_a_package() {
    for name in [".env", ".env.prod", "my_secret.md", "id_rsa", "id_ed25519", "cert.pem", "trust.jks", ".npmrc", ".git-credentials", "auth.json", ".claude.json"] {
        assert!(is_secret_name(name), "{name}");
    }
    for name in ["main.rs", "README.md", "settings.json"] {
        assert!(!is_secret_name(name), "{name}");
    }
    for name in ["auth.json", "oauth.json", "mcp-auth.json", "models-store.json", ".claude.json", "acp_token.json", "vault.kdbx", ".env.local", "key.pem", "api-token.json"] {
        assert!(is_secret_in_package(name), "{name}");
    }
    for name in ["SKILL.md", "tokens.md", "token.ts", "settings.json"] {
        assert!(!is_secret_in_package(name), "{name}");
    }
    assert!(is_secret_folder(".ssh") && is_secret_folder("Secrets") && is_secret_folder(".git"));
    assert!(!is_secret_folder("src") && !is_secret_folder("scripts"));
}

/// Copies of agents' folders that nobody listed, such as in a backup or after they were moved: what the user wrote there stays open.
#[test]
fn a_former_sign_in_folder_is_told_by_what_is_in_it() {
    let world = world();
    for file in [
        ".pi/agent/auth.json",
        ".pi/agent/sessions/s.jsonl",
        "old/codex/auth.json",
        "old/codex/config.toml",
        "proj/was/auth.json",
        "proj/was/sessions/s.jsonl",
        "proj/auth.json",
        "proj/new/auth.json",
        "proj/new/version.json",
        ".gemini-old/oauth_creds.json",
    ] {
        world.write(file);
    }
    let credentials = Credentials::new(&world.places());
    for (name, want) in [
        ("old/codex/history.jsonl", true),
        ("old/codex/config.toml", false),
        ("old/codex/prompts/p.md", false),
        ("proj/was/log/a.txt", true),
        ("proj/new/log/a.txt", true),
        // one sign alone is any project's, and Pi's own folder has both, and rules of its own
        ("proj/src/a.rs", false),
        (".pi/agent/sessions/s.jsonl", false),
        // Gemini's folder is one before anything is in it, and another by any of its sign-ins
        (".gemini/settings.json", true),
        (".gemini/GEMINI.md", false),
        (".gemini-old/history/a", true),
    ] {
        assert_eq!(credentials.is_credential(&world.home.join(name)), want, "{name}");
    }
    // a folder that was moved after the rules were made is told by the next ones
    fs::rename(world.home.join("old/codex"), world.home.join("proj/moved")).unwrap();
    assert!(Credentials::new(&world.places()).is_credential(&world.home.join("proj/moved/history.jsonl")));
}

/// Pi's folder has rules of its own while Pi uses it, by whatever name. One that Pi left behind is told by what is in it.
#[test]
fn a_pi_folder_that_is_no_longer_used_is_guarded() {
    let world = world();
    let left = world.write(".pi/agent/sessions/s.jsonl");
    for file in [".pi/agent/auth.json", "new/auth.json", "new/sessions/s.jsonl"] {
        world.write(file);
    }
    symlink(world.home.join(".pi/agent"), world.home.join("link")).unwrap();
    for (said, is_left) in [(None, false), (Some("~/.pi/agent"), false), (Some("~/link"), false), (Some("not/whole"), false), (Some("~/new"), true)] {
        let credentials = Credentials::new(&Places { pi: said.map(Into::into), ..world.places() });
        assert_eq!((credentials.is_credential(&left), refused(&left, &credentials)), (is_left, is_left), "{said:?}");
        assert_eq!(credentials.is_credential(&world.home.join("new/sessions/s.jsonl")), !is_left, "{said:?}");
        assert!(credentials.is_credential(&world.home.join(".pi/agent/mcp-auth.json")), "{said:?}");
    }
}

/// The folders for the user's own words are shown. A file that has the name of one is an agent's.
#[test]
fn a_file_is_none_of_the_folders_that_are_shown() {
    let world = world();
    let file = world.write(".claude/agents");
    let credentials = Credentials::new(&world.places());
    assert!(!credentials.is_credential(&file) && credentials.is_credential_file(&file) && refused(&file, &credentials));
    assert!(credentials.refuses(&file) && !credentials.refuses(&world.home.join(".claude")));
    // nor is a link that has such a name, or that leads to one
    let (text, by_name, leads) = (world.write("proj/a.txt"), world.home.join(".claude/skills"), world.home.join("proj/link"));
    symlink(&text, &by_name).unwrap();
    symlink(&file, &leads).unwrap();
    for link in [&by_name, &leads] {
        assert!(credentials.refuses(link) && refused(link, &credentials), "{}", link.display());
    }
    // and none is made that nobody could read then
    let new = world.home.join(".claude/commands");
    assert!(matches!(look(&new, &credentials, 100), Err(ReadError::Credential)) && !new.exists());
    let inside = world.home.join(".claude/rules/a.md");
    fs::create_dir(inside.parent().unwrap()).unwrap();
    assert!(matches!(save(look(&inside, &credentials, 100).unwrap(), b"the text", 0o666), Saved::Saved(_) | Saved::NotKept(..)));
    assert!(!refused(&inside, &credentials) && !credentials.refuses(inside.parent().unwrap()));
    assert!(!credentials.is_credential_file(&world.home.join(".claude/agents/a.md")) && !credentials.is_credential_file(&world.home.join(".claude/CLAUDE.md")));
}

/// Such a folder is no project.
#[test]
fn the_home_folder_and_what_is_above_it_are_told() {
    let world = world();
    let credentials = Credentials::new(&world.places());
    for (folder, want) in [("", true), ("..", true), ("proj/..", true), ("proj", false), (".claude", false), ("../data", false)] {
        assert_eq!(credentials.is_at_or_above_home(&world.home.join(folder)), want, "{folder}");
    }
    assert!(credentials.is_at_or_above_home(Path::new("/")) && Credentials::new(&Places::default()).is_at_or_above_home(Path::new("/")));
}

/// v1's `doc_journal_sensitive`: what only whoever sits here is shown, and what is written down nowhere else.
#[test]
fn what_is_private_is_told_by_name_and_place() {
    let world = world();
    let credentials = Credentials::new(&world.places());
    let (home, data) = (&world.home, &world.places().data);
    let site = home.join("site");
    for path in [
        site.join(".env"),
        site.join(".ENV"),
        site.join(".env.local"),
        site.join("id_ed25519.pub"),
        site.join("server.pem"),
        site.join("login.keychain-db"),
        home.join(".ssh/config"),
        data.join("control-token"),
        data.join("recovery/a.md"),
        data.join("v2/recovery/0123456789abcdef-1.txt"),
    ] {
        assert!(credentials.is_private(&path), "{}", path.display());
    }
    for path in [site.join("env"), site.join("a.env.md"), site.join("notes.md"), site.join("token.rs"), site.join("recovery/a.md"), data.join("atlas/notes.md")] {
        assert!(!credentials.is_private(&path) && !credentials.is_an_agents(&path), "{}", path.display());
    }
    // What the user wrote for an agent can be brought back after a crash. A key among it can't.
    for (path, is_private) in [(home.join(".claude/settings.json"), false), (home.join(".pi/agent/prompts/review.md"), false), (home.join(".pi/agent/.env"), true)] {
        assert!(credentials.is_an_agents(&path) && credentials.is_private(&path) == is_private, "{}", path.display());
    }
}
