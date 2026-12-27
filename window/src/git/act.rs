//! What the IDE panel asks of git: to look (`look()` of the `deckhand` module, by [`answer`]), and to do
//! what the user just pressed (`git()`, by [`Acts`]). Nothing here starts by itself.
//!
//! `git({do, root, seen, …})`, where `root` is the top of the checkout and `seen` what its state said of itself
//! ([`repo::Seen`]) as the user pressed: `switch` (`branch: {ref, commit}`), `create` (`name`, `from: {ref, commit}`,
//! `follows`), `delete` (`branch`), `fetch`, `pull`, `join` (`how`: "merge" or "rebase", after a pull that said
//! "apart"), `push`, `abort` a merge or a rebase, and `stop` what fetches, pulls or pushes there now. It says
//! `{progress}` (percent) on its way, then `{ok, state}`, with [`Trouble`]'s fields when it is not, and with where a push went (`to`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use deckhand_shell::Finds;
use gpui_kit::{App, Entity};
use serde::Deserialize;
use serde_json::{Value, json};

use super::log::{self, Asked};
use super::repo::{self, How, Named, Seen, State, Trouble, Watch};
use crate::{look::guard, surfaces::Surfaces};

fn say(found: &Finds, what: &Value) {
    found.try_send(what.to_string()).ok();
}

/// Answers `{type: "git_state" | "git_branches" | "git_name" | "git_log" | "git_commit", root, …}` once. It
/// waits for git: never on the window's thread.
pub fn answer(request: &Value, stop: &dyn Fn() -> bool) -> Value {
    let word = |key: &str| request[key].as_str().unwrap_or_default();
    let number = |key: &str| request[key].as_u64().unwrap_or(0) as usize;
    let root = Path::new(word("root"));
    let said = match word("type") {
        "git_state" => repo::state(root, stop).map(|state| json!({ "state": state })),
        "git_branches" => repo::branches(root, stop).map(|branches| json!({ "branches": branches })),
        "git_name" => repo::name_problem(root, word("name"), stop).map(|problem| json!({ "problem": problem })).map_err(|why| why.to_string()),
        "git_log" => {
            let asked = Asked { path: request["path"].as_str(), text: word("text"), skip: number("skip"), most: number("most").clamp(1, 500) };
            let guard = guard();
            log::log(root, &asked, &|path| guard.withholds(path), stop).map(|(commits, more)| json!({ "commits": commits, "more": more }))
        }
        "git_commit" => {
            let guard = guard();
            log::commit(root, word("hash"), &|path| guard.withholds(path), stop).map(|commit| json!({ "commit": commit }))
        }
        other => Err(format!("git is not asked for `{other}`")),
    };
    said.unwrap_or_else(|why| json!({ "error": why }))
}

#[derive(Clone, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum Do {
    Switch {
        branch: Named,
    },
    Create {
        name: String,
        from: Option<Named>,
        #[serde(default)]
        follows: bool,
    },
    Delete {
        branch: Named,
    },
    Fetch,
    Pull,
    Join {
        how: How,
    },
    Push,
    Abort,
    Stop,
}

impl Do {
    /// Whether files of the checkout become others.
    fn changes_files(&self) -> bool {
        match self {
            Self::Switch { .. } | Self::Pull | Self::Join { .. } | Self::Abort => true,
            Self::Create { from, .. } => from.is_some(),
            Self::Delete { .. } | Self::Fetch | Self::Push | Self::Stop => false,
        }
    }
}

#[derive(Deserialize)]
struct Request {
    root: PathBuf,
    #[serde(default)]
    seen: Seen,
    #[serde(flatten)]
    what: Do,
}

/// The files of the checkout `root` among `paths`: not those of another one that is inside it.
fn own(root: &Path, paths: Vec<String>) -> Vec<String> {
    let within = |path: &str| {
        let path = Path::new(path);
        let path = super::real(path.parent()?)?.join(path.file_name()?);
        let inside = path.strip_prefix(root).ok()?;
        let mut above = inside.ancestors().skip(1).filter(|folder| !folder.as_os_str().is_empty());
        (!above.any(|folder| root.join(folder).join(".git").exists())).then(|| super::slashed(inside))
    };
    let mut seen = HashSet::new(); // (one file may be told of by two names)
    paths.iter().filter_map(|path| within(path)).filter(|path| seen.insert(path.clone())).collect()
}

/// The first half of a pull is on the network, and may be stopped; the second is not, and may not. Where a
/// push went.
fn on_network(now: &State, what: &Do, stop: &AtomicBool, found: &Finds) -> Result<Option<String>, Trouble> {
    let mut last = None;
    let mut hears = |said: &str| {
        let now = repo::progress(said);
        if now.is_some() && now != last {
            say(found, &json!({ "progress": now }));
            last = now;
        }
    };
    let mut watch = Watch { stop: &|| stop.load(Ordering::Relaxed), hears: &mut hears };
    match what {
        Do::Fetch | Do::Pull => repo::fetch(now, matches!(what, Do::Pull), &mut watch).map(|()| None),
        Do::Push => repo::push(now, &mut watch).map(Some),
        _ => Ok(None),
    }
}

fn here(now: &State, what: &Do) -> Result<(), Trouble> {
    match what {
        Do::Switch { branch } => repo::switch(now, branch),
        Do::Create { name, from, follows } => repo::create(now, name, from.as_ref(), *follows),
        Do::Delete { branch } => repo::delete(now, branch),
        Do::Pull => repo::join(now, How::Forward),
        Do::Join { how } => repo::join(now, *how),
        Do::Abort => repo::abort(now),
        Do::Fetch | Do::Push | Do::Stop => Ok(()),
    }
}

/// What the user has git do: one thing at a time in each checkout.
#[derive(Default)]
pub struct Acts {
    /// Where something runs, and what stops it.
    running: Rc<RefCell<HashMap<PathBuf, Arc<AtomicBool>>>>,
}

impl Acts {
    /// `unsaved` names the files with text that is not saved, as they are when it is called. `holds`: whether
    /// files are being changed, when none may be saved by itself.
    fn start(&self, request: Value, found: Finds, unsaved: impl Fn(&App) -> Vec<String> + 'static, holds: impl Fn(bool, &mut App) + 'static, cx: &mut App) {
        let refuse = |found: &Finds, trouble: Trouble| say(found, &said(&Err(trouble), None));
        let Request { root, seen, what } = match serde_json::from_value(request) {
            Ok(request) => request,
            Err(why) => return refuse(&found, Trouble::new("failed", why.to_string())),
        };
        if let Do::Stop = what {
            if let Some(stop) = self.running.borrow().get(&root) {
                stop.store(true, Ordering::Relaxed);
            }
            return say(&found, &json!({ "ok": true }));
        }
        if self.running.borrow().contains_key(&root) {
            return refuse(&found, Trouble::new("failed", "Git is still at work here"));
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.running.borrow_mut().insert(root.clone(), stop.clone());
        let running = self.running.clone();
        cx.spawn(async move |cx| {
            let background = cx.background_executor().clone();
            // (asked again right before files change: to fetch may have taken a while)
            let may = async |cx: &mut gpui_kit::AsyncApp| {
                if !what.changes_files() {
                    return Ok(());
                }
                let (paths, root) = (cx.update(|cx| unsaved(cx)), root.clone());
                // (elsewhere git may name the checkout otherwise, as on a network drive: no file would seem to be in it)
                let files = background.spawn(async move { (cfg!(unix) || super::real(&root).as_ref() == Some(&root)).then(|| own(&root, paths)) }).await;
                let files = files.ok_or_else(|| Trouble::new("failed", "Whether files here have text that is not saved cannot be told: use a terminal"))?;
                if files.is_empty() { Ok(()) } else { Err(Trouble { files, ..Trouble::new("unsaved", "These files have text that is not saved") }) }
            };
            let done = async {
                may(cx).await?;
                let (at, saw, does, tells) = (root.clone(), seen.clone(), what.clone(), found.clone());
                let to = background.spawn(async move { on_network(&repo::still(&at, &saw, false)?, &does, &stop, &tells) }).await?;
                let fetched = matches!(what, Do::Pull);
                let (at, does) = (root.clone(), what.clone());
                if what.changes_files() {
                    cx.update(|cx| holds(true, cx));
                }
                let done = async {
                    may(cx).await?;
                    if !matches!(what, Do::Fetch | Do::Push) {
                        background.spawn(async move { here(&repo::still(&at, &seen, fetched)?, &does) }).await?;
                    }
                    Ok(to)
                }
                .await;
                if what.changes_files() {
                    cx.update(|cx| holds(false, cx));
                }
                done
            }
            .await;
            running.borrow_mut().remove(&root);
            let state = background.spawn(async move { repo::state(&root, &|| false).ok() }).await;
            say(&found, &said(&done, state.as_ref()));
        })
        .detach();
    }

    pub fn ask(&self, request: Value, found: Finds, surfaces: Option<Entity<Surfaces>>, cx: &mut App) {
        let held = surfaces.clone();
        let holds = move |hold, cx: &mut App| held.iter().for_each(|surfaces| surfaces.update(cx, |s, cx| s.hold_saves(hold, cx)));
        self.start(request, found, move |cx| surfaces.as_ref().map(|surfaces| surfaces.read(cx).unsaved_files(cx)).unwrap_or_default(), holds, cx);
    }
}

fn said(done: &Result<Option<String>, Trouble>, state: Option<&State>) -> Value {
    let mut told = match done {
        Ok(to) => json!({ "to": to }),
        Err(trouble) => json!(trouble),
    };
    told["ok"] = done.is_ok().into();
    told["state"] = json!(state);
    told
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::super::tests::Repo;
    use super::*;

    /// Asked by a user who sees it as it is.
    fn ask(acts: &Acts, mut request: Value, unsaved: &[PathBuf], cx: &mut TestAppContext) -> async_channel::Receiver<String> {
        request["seen"] = json!(repo::state(Path::new(request["root"].as_str().unwrap()), &|| false).unwrap().seen);
        let (found, finds) = async_channel::unbounded();
        let unsaved: Vec<String> = unsaved.iter().map(|path| path.to_str().unwrap().to_owned()).collect();
        cx.update(|cx| acts.start(request, found, move |_| unsaved.clone(), |_, _| (), cx));
        finds
    }

    async fn end(finds: async_channel::Receiver<String>) -> Value {
        loop {
            let said: Value = serde_json::from_str(&finds.recv().await.unwrap()).unwrap();
            if !said["ok"].is_null() {
                return said;
            }
        }
    }

    #[gpui_kit::test]
    async fn no_file_is_changed_under_text_that_is_not_saved(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let repo = Repo::new();
        let root: PathBuf = repo.path("").components().collect();
        let file = repo.write("src/a.rs", "one\n");
        repo.commit();
        repo.git(&["branch", "other"]);
        let other = json!({ "ref": "refs/heads/other", "commit": repo.git(&["rev-parse", "HEAD"]).trim() });
        repo.git(&["worktree", "add", "-q", "-b", "inner", "trees/inner"]);
        let inner = repo.path("trees/inner/src/a.rs");
        let acts = Acts::default();
        let asks = |what: Value| {
            let mut request = json!({ "root": root });
            request.as_object_mut().unwrap().extend(what.as_object().unwrap().clone());
            request
        };
        // (one that is open here is told of by the name it has here and by the core's)
        let dirty = [file.clone(), root.join("src/../src/a.rs"), inner.clone(), "/elsewhere/b.rs".into()];
        for what in
            [json!({"do": "switch", "branch": other}), json!({"do": "create", "name": "x", "from": other}), json!({"do": "pull"}), json!({"do": "join", "how": "rebase"}), json!({"do": "abort"})]
        {
            let said = end(ask(&acts, asks(what.clone()), &dirty, cx)).await;
            assert_eq!((&said["kind"], &said["files"], &said["state"]["branch"]), (&json!("unsaved"), &json!(["src/a.rs"]), &json!("main")), "{what}");
        }
        // a branch from here leaves every file as it is, and another checkout's text is not this one's
        assert_eq!(end(ask(&acts, asks(json!({"do": "create", "name": "new"})), &dirty, cx)).await["ok"], true);
        let said = end(ask(&acts, asks(json!({"do": "switch", "branch": other})), &[inner], cx)).await;
        assert_eq!((&said["ok"], &said["state"]["branch"]), (&json!(true), &json!("other")), "{said}");
        assert_eq!(end(ask(&acts, json!({"do": "force", "root": root}), &[], cx)).await["ok"], false);
    }

    // A fetch takes a while: what is typed by then is not to be pulled under.
    #[gpui_kit::test]
    async fn text_typed_during_the_fetch_stops_the_pull(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let (repo, hub) = (Repo::new(), tempfile::tempdir().unwrap());
        let root: PathBuf = repo.path("").components().collect();
        let file = repo.write("a", "1\n");
        repo.commit();
        repo.git(&["init", "-q", "--bare", hub.path().to_str().unwrap()]);
        repo.git(&["remote", "add", "origin", hub.path().to_str().unwrap()]);
        repo.write("a", "2\n");
        repo.commit();
        repo.git(&["push", "-q", "-u", "origin", "HEAD:main"]);
        repo.git(&["reset", "-q", "--hard", "HEAD^"]);
        let (found, finds) = async_channel::unbounded();
        let (asked, held) = (std::cell::Cell::new(0), Rc::new(RefCell::new(Vec::new())));
        let (holds, at) = (held.clone(), held.clone());
        let typed = move |_: &App| {
            asked.set(asked.get() + 1);
            // (nothing is saved by itself from before it is asked for the last time)
            assert_eq!(*at.borrow(), vec![true; asked.get() - 1]);
            if asked.get() == 1 { vec![] } else { vec![file.to_str().unwrap().to_owned()] }
        };
        let acts = Acts::default();
        let seen = repo::state(&root, &|| false).unwrap().seen;
        cx.update(|cx| acts.start(json!({"do": "pull", "root": root, "seen": seen}), found, typed, move |hold, _| holds.borrow_mut().push(hold), cx));
        let said = end(finds).await;
        assert_eq!(*held.borrow(), [true, false]);
        assert_eq!((&said["kind"], &said["files"], &said["state"]["behind"]), (&json!("unsaved"), &json!(["a"]), &json!(1)), "{said}");
        assert_eq!(std::fs::read_to_string(repo.path("a")).unwrap(), "1\n");
        assert_eq!(end(ask(&acts, json!({"do": "pull", "root": root}), &[], cx)).await["state"]["behind"], 0);
    }

    // Between the two halves of a pull the checkout may go to another branch, in a terminal.
    #[cfg(unix)]
    #[gpui_kit::test]
    async fn what_is_another_by_the_end_of_the_fetch_is_not_pulled(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let (repo, hub) = (Repo::new(), tempfile::tempdir().unwrap());
        let root: PathBuf = repo.path("").components().collect();
        repo.write("a", "1\n");
        repo.commit();
        repo.git(&["init", "-q", "--bare", hub.path().to_str().unwrap()]);
        repo.git(&["remote", "add", "origin", hub.path().to_str().unwrap()]);
        repo.write("a", "2\n");
        repo.commit();
        repo.git(&["push", "-q", "-u", "origin", "HEAD:main"]);
        repo.git(&["reset", "-q", "--hard", "HEAD^"]);
        repo.git(&["branch", "--track", "beside", "origin/main"]);
        repo.git(&["branch", "-f", "beside", "main"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", "main"]); // as before that push
        // (git has this at the end of what it fetched)
        repo.program(".git/hooks/reference-transaction", "#!/bin/sh\n[ \"$1\" = committed ] && grep -q refs/remotes && echo 'ref: refs/heads/beside' > .git/HEAD\nexit 0\n");
        let acts = Acts::default();
        let (found, finds) = async_channel::unbounded();
        let held = Rc::new(RefCell::new(Vec::new()));
        let holds = held.clone();
        let seen = repo::state(&root, &|| false).unwrap().seen;
        cx.update(|cx| acts.start(json!({"do": "pull", "root": root, "seen": seen}), found, |_| vec![], move |hold, _| holds.borrow_mut().push(hold), cx));
        let said = end(finds).await;
        assert_eq!(*held.borrow(), [true, false], "saves are released on every exit");
        assert_eq!((&said["kind"], &said["state"]["branch"], &said["state"]["behind"]), (&json!("moved"), &json!("beside"), &json!(1)), "{said}");
        // and one that is another as it is pressed is not started at all
        let old = json!({"do": "abort", "root": root, "seen": {}});
        let (found, finds) = async_channel::unbounded();
        cx.update(|cx| acts.start(old, found, |_| vec![], |_, _| (), cx));
        assert_eq!(end(finds).await["kind"], "moved");
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    async fn one_thing_runs_in_a_checkout_until_it_ends_or_is_stopped(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let (repo, hub) = (Repo::new(), tempfile::tempdir().unwrap());
        let root: PathBuf = repo.path("").components().collect();
        repo.write("a", "1\n");
        repo.commit();
        repo.git(&["init", "-q", "--bare", hub.path().to_str().unwrap()]);
        repo.git(&["remote", "add", "origin", hub.path().to_str().unwrap()]);
        repo.program(".git/hooks/pre-push", "#!/bin/sh\necho 'Writing objects:  50% (1/2)' >&2\necho 'Writing objects:  50% (1/2)' >&2\n");
        let acts = Acts::default();
        // (it starts once this waits for it)
        let pushing = ask(&acts, json!({"do": "push", "root": root}), &[], cx);
        let second = end(ask(&acts, json!({"do": "fetch", "root": root}), &[], cx)).await;
        assert_eq!(second["why"], "Git is still at work here");
        let pushing = {
            assert_eq!(end(ask(&acts, json!({"do": "stop", "root": root}), &[], cx)).await["ok"], true);
            end(pushing).await
        };
        assert_eq!((&pushing["kind"], &pushing["state"]["unpushed"]), (&json!("stopped"), &Value::Null), "{pushing}");
        let pushing = ask(&acts, json!({"do": "push", "root": root}), &[], cx);
        let mut half = 0;
        let said = loop {
            let said: Value = serde_json::from_str(&pushing.recv().await.unwrap()).unwrap();
            half += usize::from(said == json!({"progress": 50}));
            if !said["ok"].is_null() {
                break said;
            }
        };
        assert_eq!(half, 1, "each step is told once");
        assert_eq!((&said["ok"], &said["state"]["upstream"], &said["to"]), (&json!(true), &json!("origin/main"), &json!("origin/main")), "{said}");
    }

    #[test]
    fn the_panel_is_answered_once() {
        let repo = Repo::new();
        repo.write("a", "1\n");
        repo.commit();
        let ask = |mut request: Value| {
            request["root"] = json!(repo.path(""));
            answer(&request, &|| false)
        };
        assert_eq!(ask(json!({"type": "git_state"}))["state"]["branch"], "main");
        assert_eq!(ask(json!({"type": "git_branches"}))["branches"][0]["here"], true);
        assert_eq!(ask(json!({"type": "git_name", "name": "main"}))["problem"], "There is a branch of this name");
        let log = ask(json!({"type": "git_log", "path": null, "text": "", "most": 5}));
        assert_eq!((&log["commits"][0]["subject"], &log["more"]), (&json!("a commit"), &json!(false)));
        assert_eq!(ask(json!({"type": "git_commit", "hash": log["commits"][0]["hash"]}))["commit"]["count"], 1);
        assert!(ask(json!({"type": "git_push"}))["error"].is_string());
    }
}
