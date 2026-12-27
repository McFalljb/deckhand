//! What the panels look up in the files of this Mac (`look()` of the `deckhand` module): off the
//! window's thread, and never what the core hides (`deckhand_find::Guard`).
//!
//! - `{type: "search", root, text, case, word, regex, include, exclude, ignored}`: text in the project's
//!   files ([`deckhand_find::Query`]). It answers `{files: [{path, rel, count, rest, hits: [{line, column, text, at}]}]}`
//!   as it finds them, no more than [`PORTION`] hits at a time (`rest`: more of the file before), then `{done: true, more, note, plan}`, or `{error}` for words or globs that are wrong.
//!   A file with unsaved changes in the editor is looked through as it is there. With `replace`, what is to
//!   be there instead, a hit has `with` when that is another text, a file `stays` (why) when nothing in it can
//!   be replaced, and `plan` is the number to replace it by ([`crate::replace`]). `again`: it is the search
//!   before, and what was put in since is not offered.
//! - `{type: "files", root, text, most}`: the project's files whose names or paths answer `text` best, or
//!   for none the ones the user was in last. It answers `{files: [{path, name, folder, at, recent}]}` once;
//!   `at` is what matched of the name, in bytes.
//! - `{type: "symbols", tab}`: what the file in a tab has in it, or without `tab` the one on screen
//!   ([`Surfaces::follow_symbols`]). It answers `{symbols: [{name, kind, line, column, depth, detail}], at}` now
//!   and at each change, and `{at}` when the caret goes to another of them, until it is stopped; `at` is the
//!   place in `symbols` of the one it is in, or null.
//! - `{type: "git_state" | "git_branches" | "git_name" | "git_log" | "git_commit", root, …}`: what git has of a
//!   checkout, once ([`git::act::answer`]).

use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use deckhand_core_client::env::Env;
use deckhand_editor::settings::FileRules;
use deckhand_find::{Account, Agent, Found, Guard, Places, Plan, Query, list, replace::keep_put_in, score, search};
use deckhand_protocol::view::AccountRow;
use deckhand_shell::Finds;
use gpui_kit::{App, Entity};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{TEST_HOOKS, app::user_data_dir, git, surfaces::Surfaces};

/// The list of a project's files is made again after this: a file may have come.
const LISTED: Duration = Duration::from_secs(5);

/// A project's files, and when they were listed.
struct Listed {
    root: PathBuf,
    since: Instant,
    files: Vec<String>,
}

#[derive(Default)]
pub struct Look {
    /// of the project that was looked in last
    listed: Arc<Mutex<Option<Listed>>>,
    /// what the last search that is to replace found
    pub plan: Planned,
}

/// A plan by its number: another search is another.
pub type Planned = Arc<Mutex<Option<(u64, Plan)>>>;

#[derive(Deserialize)]
struct Wanted {
    root: PathBuf,
    #[serde(default)]
    text: String,
    most: usize,
}

/// The folders of the accounts that the user added, of Claude, Codex and Antigravity, and whether each was taken from the list
/// since: its sign-in can still be there.
type Accounts = [Vec<(PathBuf, bool)>; 3];
const NO_ACCOUNTS: Accounts = [Vec::new(), Vec::new(), Vec::new()];
#[cfg(not(test))]
static ACCOUNTS: Mutex<Accounts> = Mutex::new(NO_ACCOUNTS);
// (each test has a thread and a user of its own)
#[cfg(test)]
thread_local!(static ACCOUNTS: Mutex<Accounts> = const { Mutex::new(NO_ACCOUNTS) });

fn accounts<T>(of: impl FnOnce(&mut Accounts) -> T) -> T {
    let of = |accounts: &Mutex<Accounts>| of(&mut accounts.lock().unwrap_or_else(|broken| broken.into_inner()));
    #[cfg(test)]
    {
        ACCOUNTS.with(of)
    }
    #[cfg(not(test))]
    {
        of(&ACCOUNTS)
    }
}

/// These are the user's accounts now.
pub fn know_accounts(rows: &[AccountRow]) {
    accounts(|known| listed(known, rows));
}

fn listed(known: &mut Accounts, rows: &[AccountRow]) {
    for (known, harness) in known.iter_mut().zip(["claude", "codex", "antigravity"]) {
        let now = rows.iter().filter(|row| row.harness.as_str() == harness).filter_map(|row| Some(PathBuf::from(row.folder.as_ref()?.get().as_str())));
        known.iter_mut().for_each(|(_, removed)| *removed = true);
        for dir in now {
            known.retain(|(known, _)| *known != dir);
            known.push((dir, false));
        }
    }
}

/// Antigravity's accounts and those that were, by the list that Deckhand and Pi share (`deckhand_files::accounts`). The core's views
/// don't have the second ones, and a window that has just started has seen neither.
fn antigravity_accounts(data: &Path) -> Vec<(PathBuf, bool)> {
    let list: Value = std::fs::read(data.join("antigravity/accounts.json")).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
    let rows = |name: &str| list[name].as_array().into_iter().flatten();
    let of = |folder: &Value, removed| folder.as_str().map(|folder| (folder.into(), removed));
    rows("accounts").filter_map(|account| of(&account["dir"], false)).chain(rows("removedDirs").filter_map(|folder| of(folder, true))).collect()
}

/// What is never shown. It is made anew each time: an account may have come since.
pub fn guard() -> Guard {
    // (a test has no user, and does not look at this one's files)
    let (env, data) = if cfg!(test) { (Env::fixed(true, &[("HOME", "/nobody")]), "/nobody/data".into()) } else { (Env::process(TEST_HOOKS), user_data_dir().unwrap_or_default()) };
    guard_of(&env, data, accounts(|known| known.clone()))
}

fn guard_of(env: &Env, data: PathBuf, [claude_accounts, codex_accounts, mut antigravity_accounts]: Accounts) -> Guard {
    let place = |said: Option<String>| said.map(PathBuf::from);
    let home = place(env.get("HOME"));
    let run = if cfg!(target_os = "linux") { home.as_ref().map(|home| home.join(".local/state/deckhand/run")) } else { Some(data.join("run")) };
    antigravity_accounts.extend(self::antigravity_accounts(&data));
    let accounts = [(Agent::Claude, claude_accounts), (Agent::Codex, codex_accounts), (Agent::Antigravity, antigravity_accounts)];
    Guard::new(&Places {
        home,
        pi: place(env.get("PI_CODING_AGENT_DIR")),
        claude: place(env.get("CLAUDE_CONFIG_DIR")),
        codex: place(env.get("CODEX_HOME")),
        copilot: place(env.get("COPILOT_HOME")),
        config: place(env.get("XDG_CONFIG_HOME")),
        data,
        run,
        accounts: accounts.into_iter().flat_map(|(agent, dirs)| dirs.into_iter().map(move |(dir, removed)| Account { agent, dir, removed })).collect(),
    })
}

/// `.editorconfig` files are no larger.
const CONFIG_MAX: u64 = 1 << 20;

/// What goes for a file in the editors, whatever their settings say. It reads files: not on the window's thread.
pub fn rules(path: &Path) -> FileRules {
    let guard = guard();
    // (another name of it may say that it holds a secret; and a save takes the file from that name)
    #[cfg(unix)]
    let names = std::fs::metadata(path).map_or(1, |file| std::os::unix::fs::MetadataExt::nlink(&file));
    #[cfg(not(unix))]
    let names = 1;
    FileRules { secret: guard.withholds(path), by_hand: names > 1, ..FileRules::read(path, |config| Some(guard.open_linked(config, CONFIG_MAX)?.0)) }
}

/// Those of a file on another machine: nothing of it is here to be read.
pub fn rules_elsewhere(path: &Path) -> FileRules {
    FileRules { secret: deckhand_find::guard::is_secret_name(path), by_hand: true, ..Default::default() }
}

/// The folders whose `.editorconfig` speaks of `path`, but for the user's own and those it is in: far too much
/// goes on there to be watched.
pub fn config_folders(path: &Path) -> impl Iterator<Item = &Path> {
    // (a test has no user)
    let home = PathBuf::from(if cfg!(test) { "/nobody".into() } else { Env::process(TEST_HOOKS).get("HOME").unwrap_or_default() });
    path.ancestors().skip(1).take_while(move |dir| dir.parent().is_some() && !home.starts_with(dir))
}

fn say(found: &Finds, what: Value) {
    found.try_send(what.to_string()).ok();
}

impl Look {
    pub fn ask(&self, request: Value, found: Finds, surfaces: Option<Entity<Surfaces>>, cx: &mut App) {
        let again = request["again"] == true;
        match request["type"].as_str() {
            Some("search") => match serde_json::from_value::<Query>(request) {
                Ok(mut query) => {
                    let unsaved = surfaces.map(|s| s.read(cx).unsaved_texts(cx)).unwrap_or_default();
                    let plan = self.plan.clone();
                    let look = async move {
                        query.unsaved = unsaved.into_iter().filter_map(|(file, text)| Some((file.place()?, text.to_string()))).collect();
                        look_for(&query, again, &plan, &found);
                    };
                    cx.background_executor().spawn(look).detach();
                }
                Err(error) => say(&found, json!({ "error": error.to_string() })),
            },
            Some("files") => match serde_json::from_value::<Wanted>(request) {
                Ok(wanted) => {
                    let recent = surfaces.map(|s| s.read(cx).recent_files()).unwrap_or_default();
                    let listed = self.listed.clone();
                    cx.background_executor().spawn(async move { say(&found, files(&wanted, &recent, &listed, &|| found.is_closed())) }).detach();
                }
                Err(error) => say(&found, json!({ "error": error.to_string() })),
            },
            Some("symbols") => match surfaces {
                Some(surfaces) => surfaces.update(cx, |s, cx| s.follow_symbols(request["tab"].as_u64().unwrap_or(0), found, cx)),
                None => say(&found, json!({ "symbols": [] })),
            },
            Some(kind) if kind.starts_with("git_") => {
                cx.background_executor().spawn(async move { say(&found, git::act::answer(&request, &|| found.is_closed())) }).detach();
            }
            _ => say(&found, json!({ "error": "there is nothing of that kind to look up" })),
        }
    }
}

/// (Whoever types on meanwhile waits for the one list: another would take as long.)
fn files(wanted: &Wanted, recent: &[String], listed: &Mutex<Option<Listed>>, stop: &(dyn Fn() -> bool + Sync)) -> Value {
    if cfg!(not(unix)) {
        return json!({ "files": [], "error": "Files are not listed on this system yet" }); // (the guard hides every one)
    }
    let Ok(root) = wanted.root.canonicalize() else { return json!({ "files": [] }) };
    let mut listed = listed.lock().unwrap_or_else(|broken| broken.into_inner());
    let known = match listed.take().filter(|l| l.root == root && l.since.elapsed() < LISTED) {
        Some(known) => known,
        None => {
            let guard = guard();
            let files = if guard.refuses_root(&root) { Vec::new() } else { list(&root, &guard, false, stop) };
            if stop() {
                return json!({ "files": [] }); // nobody waits, and these may not be all
            }
            Listed { root, since: Instant::now(), files }
        }
    };
    let known = listed.insert(known);
    // (a recent file is named by the path it was opened by, which may have links in it)
    let recent: Vec<&str> = recent.iter().filter_map(|path| Path::new(path).strip_prefix(&wanted.root).or_else(|_| Path::new(path).strip_prefix(&known.root)).ok()?.to_str()).collect();
    let row = |rel: &str, spans: &[Range<usize>], recent: bool| {
        let (folder, name) = rel.rsplit_once('/').unwrap_or(("", rel));
        let start = rel.len() - name.len();
        let at: Vec<[usize; 2]> = spans.iter().filter(|span| span.end > start).map(|span| [span.start.max(start) - start, span.end - start]).collect();
        json!({ "path": wanted.root.join(rel), "name": name, "folder": folder, "at": at, "recent": recent })
    };
    let rows: Vec<Value> = if wanted.text.trim().is_empty() {
        let others = known.files.iter().map(String::as_str).filter(|rel| !recent.contains(rel)).map(|rel| row(rel, &[], false));
        recent.iter().filter(|rel| known.files.binary_search_by(|file| file.as_str().cmp(rel)).is_ok()).map(|rel| row(rel, &[], true)).chain(others).take(wanted.most).collect()
    } else {
        score::best(&wanted.text, known.files.iter().map(String::as_str), wanted.most).iter().map(|(rel, scored)| row(rel, &scored.spans, false)).collect()
    };
    json!({ "files": rows })
}

/// A panel makes rows of this many and the window draws, before the next: it may pass only so much at once.
const PORTION: usize = 400;

fn portions(files: Vec<Found>) -> Vec<Value> {
    let (mut out, mut own, mut size) = (Vec::new(), Vec::new(), 0);
    for file in files {
        for (i, hits) in file.hits.chunks(PORTION).enumerate() {
            if size + hits.len() > PORTION {
                out.push(json!({ "files": std::mem::take(&mut own) }));
                size = 0;
            }
            size += hits.len();
            own.push(json!({ "path": file.path, "rel": file.rel, "count": file.hits.len(), "rest": i > 0, "hits": hits, "stays": file.stays }));
        }
    }
    out.push(json!({ "files": own }));
    out
}

fn look_for(query: &Query, again: bool, planned: &Planned, found: &Finds) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let mut plan = Plan::new(query.root.canonicalize().unwrap_or_default());
    let put_in = planned.lock().unwrap_or_else(|broken| broken.into_inner()).as_ref().filter(|_| again).map(|(_, plan)| plan.put_in()).unwrap_or_default();
    let ended = search(query, &guard(), &|| found.is_closed(), &mut |mut files| {
        if query.replace.is_some() {
            keep_put_in(&mut files, &put_in);
            plan.add(&files, &put_in);
        }
        portions(files).into_iter().for_each(|some| say(found, some));
    });
    say(
        found,
        match ended {
            Ok(done) => {
                let number = query.replace.is_some().then(|| NEXT.fetch_add(1, Ordering::Relaxed));
                if let Some(number) = number.filter(|_| !found.is_closed()) {
                    *planned.lock().unwrap_or_else(|broken| broken.into_inner()) = Some((number, plan));
                }
                json!({ "done": true, "more": done.more, "note": done.note, "plan": number })
            }
            Err(why) => json!({ "error": why }),
        },
    );
}

#[cfg(test)]
mod tests {
    use deckhand_find::Hit;

    use super::*;

    #[test]
    fn what_is_found_comes_in_portions() {
        let file = |rel: &str, hits: usize| Found {
            path: rel.into(),
            rel: rel.into(),
            hits: (0..hits).map(|i| Hit { line: i as u64 + 1, column: 1, text: "x".into(), at: [0, 1], with: None, edit: None }).collect(),
            stays: None,
            digest: Default::default(),
        };
        let told = portions(vec![file("a", 3), file("b", 2 * PORTION + 1), file("c", 1)]);
        let said: Vec<Vec<_>> =
            told.iter().map(|some| some["files"].as_array().unwrap().iter().map(|f| (f["rel"].as_str().unwrap(), f["rest"] == true, f["hits"].as_array().unwrap().len())).collect()).collect();
        assert_eq!(said, [vec![("a", false, 3)], vec![("b", false, PORTION)], vec![("b", true, PORTION)], vec![("b", true, 1), ("c", false, 1)]]);
        assert_eq!(told[3]["files"][0]["count"], 2 * PORTION + 1);
    }

    #[cfg(unix)] // (elsewhere the guard hides every file)
    #[test]
    fn a_secret_by_any_of_its_names_is_no_file_to_save_by_itself() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".editorconfig"), "root = true\n[*]\nindent_size = 3\n").unwrap();
        for file in ["a.rs", ".env"] {
            std::fs::write(dir.path().join(file), "x").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join(".env"), dir.path().join("plain.txt")).unwrap();
        let of = |file: &str| rules(&dir.path().join(file));
        assert_eq!((of("a.rs").secret, of("a.rs").tab_size), (false, Some(3)));
        assert_eq!((of(".env").secret, of("plain.txt").secret), (true, true));
        assert!(!of("not there yet.rs").secret);
        // one with another name, which it would lose, is the user's own to save
        assert!(!of("a.rs").by_hand);
        std::fs::hard_link(dir.path().join("a.rs"), dir.path().join("b.rs")).unwrap();
        assert_eq!((of("a.rs").by_hand, of("b.rs").by_hand), (true, true));
        assert!(!of("plain.txt").by_hand);
    }

    #[cfg(unix)]
    #[test]
    fn an_editorconfig_that_leads_to_a_guarded_file_says_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join(".editorconfig");
        std::fs::write(dir.path().join("a.rs"), "x").unwrap();
        let of = |leads: &str| {
            std::fs::remove_file(&config).ok();
            std::fs::write(dir.path().join(leads), "root = true\n[*]\nindent_size = 3\n").unwrap();
            std::os::unix::fs::symlink(dir.path().join(leads), &config).unwrap();
            rules(&dir.path().join("a.rs")).tab_size
        };
        assert_eq!((of("shared.ini"), of(".env")), (Some(3), None));
    }

    #[test]
    fn the_folders_of_a_projects_config_are_those_above_the_file() {
        let of = |path: &'static str| config_folders(Path::new(path)).map(|dir| dir.to_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(of("/nobody/code/p/a.rs"), ["/nobody/code/p", "/nobody/code"]);
        assert_eq!(of("/w/p/a.rs"), ["/w/p", "/w"]);
        assert_eq!(of("/nobody/a.rs"), [] as [&str; 0]);
    }

    #[cfg(unix)] // (elsewhere none is listed, and that is said)
    #[test]
    fn files_are_the_recent_ones_and_then_the_best() {
        let dir = tempfile::tempdir().unwrap();
        for file in ["src/main.rs", "src/domain/list.rs", "README.md", ".env"] {
            std::fs::create_dir_all(dir.path().join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.path().join(file), "").unwrap();
        }
        let listed = Mutex::default();
        // whoever left before all were found leaves no half of a list to the next
        files(&Wanted { root: dir.path().into(), text: String::new(), most: 10 }, &[], &listed, &|| true);
        assert!(listed.lock().unwrap().is_none());
        let path = |file: &str| dir.path().join(file).to_str().unwrap().to_owned();
        let recent = [path("src/domain/list.rs"), "/elsewhere/a.rs".into(), path("gone.rs"), path(".env")];
        let found = |text: &str| files(&Wanted { root: dir.path().into(), text: text.into(), most: 10 }, &recent, &listed, &|| false)["files"].as_array().unwrap().clone();
        let told: Vec<_> = found("").iter().map(|f| (f["name"].as_str().unwrap().to_owned(), f["folder"].as_str().unwrap().to_owned(), f["recent"] == true)).collect();
        assert_eq!(told, [("list.rs".into(), "src/domain".into(), true), ("README.md".into(), String::new(), false), ("main.rs".into(), "src".into(), false)]);
        let main = &found("main")[0];
        assert_eq!((&main["name"], &main["at"], main["path"].as_str()), (&json!("main.rs"), &json!([[0, 4]]), Some(&*path("src/main.rs"))));
        // the folder's part of a match is not the name's
        assert_eq!(found("src/ma")[0]["at"], json!([[0, 2]]));
        assert!(found("zzz").is_empty());
    }

    // Deckhand has just started, and no view has come: an account that was taken from the list long ago is in the list's file alone.
    #[cfg(unix)] // (elsewhere the guard hides every file)
    #[test]
    fn a_former_accounts_sign_in_is_withheld_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (data, project) = (root.join("data"), root.join("project"));
        for dir in [&project, &data.join("antigravity")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let other_name = |folder: &str| {
            let sign_in = root.join(folder).join("antigravity-acp/acp_token.json");
            std::fs::create_dir_all(sign_in.parent().unwrap()).unwrap();
            std::fs::write(&sign_in, "made up").unwrap();
            std::fs::hard_link(sign_in, project.join(format!("{folder}.txt"))).unwrap();
            project.join(format!("{folder}.txt"))
        };
        let (removed, listed, nobodys) = (other_name("removed"), other_name("listed"), other_name("nobodys"));
        let list = json!({ "accounts": [{ "name": "work", "dir": root.join("listed") }, { "name": "default" }], "removedDirs": [root.join("removed"), 3] });
        let withheld = || {
            let guard = guard_of(&Env::fixed(false, &[("HOME", root.join("me").to_str().unwrap())]), data.clone(), Accounts::default());
            [&removed, &listed, &nobodys].map(|file| guard.withholds(file))
        };
        assert_eq!(withheld(), [false; 3], "there is no list");
        std::fs::write(data.join("antigravity/accounts.json"), list.to_string()).unwrap();
        assert_eq!(withheld(), [true, true, false]);
    }

    // Everything the core keeps from being read, told as the window is told of it: by the environment and by its views.
    #[cfg(unix)] // (elsewhere the guard hides every file, and AccountRow.folder requires a Unix HostPath)
    #[test]
    fn the_sign_ins_the_core_guards_are_never_shown() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // (never `paths::data_dir`: that is this user's own, whatever HOME says)
        let (home, away, data) = (root.join("me"), root.join("away"), root.join("data"));
        let env = Env::fixed(false, &[("HOME", home.to_str().unwrap()), ("PI_CODING_AGENT_DIR", "~"), ("COPILOT_HOME", home.to_str().unwrap())]);
        // (under a name that says nothing, a sign-in is known by the file it is)
        let sign_ins = [
            home.join("oauth.json"),
            home.join("mcp-auth.json"),
            home.join("cursor-sdk-1.json"),
            home.join("intercom/anything"),
            home.join("config.json"),
            home.join("providers.json"),
            home.join("mcp-secrets/a"),
            data.join("web_push_vapid.json"),
            away.join("agy/antigravity-acp/acp_token.json"),
            away.join("agy-was/antigravity-acp/acp_token.json"),
            away.join("claude-was/.credentials.json"),
            away.join("codex-was/auth.json"),
        ];
        let hidden = [data.join("antigravity/profiles/new/GEMINI.md"), away.join("codex-had/sessions/a.jsonl"), away.join("agy-had/brain/a.md")];
        // (a folder that is no account any more and has nothing of one is the user's again)
        let shown = [home.join("code/config.json"), away.join("agy-back/a.md"), away.join("claude-back/a.md"), away.join("codex-back/a.md")];
        for (n, file) in sign_ins.iter().chain(&hidden).chain(&shown).chain([&away.join("agy-had/antigravity/installation_id")]).enumerate() {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "made up").unwrap();
            std::fs::hard_link(file, root.join(format!("{n}.txt"))).unwrap();
        }
        let rows = |names: &[(&str, &str)]| -> Vec<AccountRow> {
            let row = |(harness, name): &(&str, &str)| json!({ "harness": harness, "account": name, "is_default": false, "can_remove": true, "folder": away.join(name) });
            names.iter().map(|name| serde_json::from_value(row(name)).unwrap()).collect()
        };
        let gone = ["agy-was", "agy-had", "agy-back"]
            .map(|name| ("antigravity", name))
            .into_iter()
            .chain([("claude", "claude-was"), ("claude", "claude-back")])
            .chain(["codex-was", "codex-had", "codex-back"].map(|name| ("codex", name)));
        let mut accounts = Accounts::default();
        listed(&mut accounts, &rows(&gone.collect::<Vec<_>>()));
        listed(&mut accounts, &rows(&[("antigravity", "agy")]));
        let guard = guard_of(&env, data, accounts);
        let known = |n: usize| guard.withholds(&root.join(format!("{n}.txt")));
        for (n, file) in sign_ins.iter().enumerate() {
            assert!(known(n) && guard.hides(file), "{}", file.display());
        }
        assert!(sign_ins.iter().all(|file| guard.withholds(file)) && (sign_ins.len()..sign_ins.len() + hidden.len()).all(|n| !known(n)));
        for (file, hides) in hidden.iter().map(|file| (file, true)).chain(shown.iter().map(|file| (file, false))) {
            assert_eq!(guard.withholds(file), hides, "{}", file.display());
        }
    }
}
