//! Replacing what the project's search found, and the one Undo after it (`replace()` of the `deckhand`
//! module, which only the user's own press gets here).
//!
//! - `{plan, out, only}`: does what the search with that `plan` found ([`crate::look`]), but for the places
//!   named in `out`; `only`: that one place or file ([`Plan::jobs`] has the names). It answers `{done, of}`
//!   in files as it goes on, then `{over: true, places, files, left: [[file, why]], moved: {place: column}}`, or `{error}`.
//! - `{stop: true}`: what runs stops after the file it is at, and says so in its own answer.
//!
//! A file that is open is changed as the user would change it, in one step of its undo: one that was saved
//! is saved again, one that was not stays unsaved. Any other is written by [`stage`]. Either way only the
//! very text that was searched is changed, and what cannot be is left as it is and named.
//!
//! The Undo is the same the other way round, of the last replace. It keeps the replaced texts and those in
//! their place, [`deckhand_find::replace::UNDO_MAX`] at most, until the next replace or the window's end.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use deckhand_editor::{
    doc_store::Document,
    doc_sync::{OpEnd, SyncEvent},
    ops::Op,
};
use deckhand_find::{
    Job, gate, real_path,
    replace::{CHANGED, Moved},
    stage,
};
use deckhand_kit::Tone;
use deckhand_shell::Finds;
use gpui_kit::{App, AppContext as _, AsyncApp, Entity, FutureExt as _};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    look::{Planned, guard},
    surfaces::Surfaces,
};

/// So many files are written before it looks again which are open.
const AT_ONCE: usize = 16;
/// The core has this long to answer for a document. It does at once, unless it is gone.
const ANSWERS: Duration = Duration::from_secs(10);
/// So many files are named in a message.
const NAMED: usize = 3;
const NO_ANSWER: &str = "Deckhand's background core does not answer";

#[derive(Deserialize)]
struct Asked {
    plan: u64,
    #[serde(default)]
    out: HashSet<String>,
    only: Option<String>,
}

struct Undo {
    root: PathBuf,
    jobs: Vec<Job>,
}

/// What became of a replace, or of its undo.
#[derive(Default, Debug)]
pub struct Outcome {
    pub undo: bool,
    pub places: usize,
    pub files: usize,
    /// How many files were to be done.
    pub of: usize,
    pub stopped: bool,
    /// The files that are as they were, or changed and not saved, and why.
    pub left: Vec<(String, String)>,
    pub unsaved: Vec<(String, String)>,
    pub moved: Moved,
}

impl Outcome {
    /// What the user is told, and whether there is something for them to look at.
    pub fn says(&self) -> (Tone, String) {
        let some = |count: usize, one: &str| format!("{count} {one}{}", if count == 1 { "" } else { "s" });
        let named = |files: &[(String, String)]| {
            let more = files.len().saturating_sub(NAMED);
            let named: Vec<String> = files.iter().take(NAMED).map(|(rel, why)| format!("{rel} ({why})")).collect();
            format!("{}{}", named.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() })
        };
        let mut said = match (self.files, self.undo) {
            (0, true) => "Nothing was put back.".into(),
            (0, false) => "Nothing was replaced.".into(),
            (files, undo) => format!("{} {} in {}.", if undo { "Put back" } else { "Replaced" }, some(self.places, "place"), some(files, "file")),
        };
        if self.stopped {
            said.push_str(&format!(" It was stopped: {} not reached.", some(self.of - self.files - self.left.len(), "file")));
        }
        if !self.left.is_empty() {
            said.push_str(&format!(" Left as {}: {}.", if self.left.len() == 1 { "it is" } else { "they are" }, named(&self.left)));
        }
        if !self.unsaved.is_empty() {
            said.push_str(&format!(" Changed but not saved: {}.", named(&self.unsaved)));
        }
        (if self.left.is_empty() && self.unsaved.is_empty() && !self.stopped { Tone::Success } else { Tone::Warning }, said)
    }
}

#[derive(Clone)]
pub struct Replace {
    plan: Planned,
    undo: Rc<RefCell<Option<Undo>>>,
    /// While one runs: whether it is to stop.
    stop: Rc<RefCell<Option<Arc<AtomicBool>>>>,
}

impl Replace {
    pub fn new(plan: Planned) -> Self {
        Self { plan, undo: Rc::default(), stop: Rc::default() }
    }

    pub fn can_undo(&self) -> bool {
        self.undo.borrow().is_some() && self.stop.borrow().is_none()
    }

    /// `over` hears how it ended, unless there was nothing to do.
    pub fn ask(&self, request: Value, told: Finds, surfaces: Entity<Surfaces>, over: impl FnOnce(&Outcome, &mut App) + 'static, cx: &mut App) {
        if request["stop"] == true {
            if let Some(stop) = &*self.stop.borrow() {
                stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let say = move |what: Value| drop(told.try_send(what.to_string()));
        let asked = match serde_json::from_value::<Asked>(request) {
            Ok(asked) => asked,
            Err(error) => return say(json!({ "error": error.to_string() })),
        };
        let planned = self.plan.lock().unwrap_or_else(|broken| broken.into_inner());
        let found = planned.as_ref().filter(|(number, _)| *number == asked.plan).map(|(_, plan)| (plan.root.clone(), plan.jobs(&asked.out, asked.only.as_deref())));
        drop(planned);
        let Some((root, jobs)) = found else { return say(json!({ "error": "These are the results of another search. Search again." })) };
        let (this, plan) = (self.clone(), self.plan.clone());
        self.run(root.clone(), jobs, surfaces, say.clone(), cx, move |mut outcome, done, cx| {
            let mut planned = plan.lock().unwrap_or_else(|broken| broken.into_inner());
            if let Some((_, plan)) = planned.as_mut().filter(|(number, _)| *number == asked.plan) {
                outcome.moved = done.iter().flat_map(|(job, back)| plan.did(job, back)).collect();
            }
            drop(planned);
            if !done.is_empty() {
                *this.undo.borrow_mut() = Some(Undo { root, jobs: done.into_iter().map(|(_, back)| back).collect() });
            }
            let moved: HashMap<&str, usize> = outcome.moved.iter().map(|(name, column)| (&**name, *column)).collect();
            say(json!({ "over": true, "places": outcome.places, "files": outcome.files, "left": outcome.left, "moved": moved }));
            over(&outcome, cx);
        });
    }

    /// Puts back what the last replace replaced, in every file that is as it left it. What is left of it can be asked for again.
    pub fn undo(&self, surfaces: Entity<Surfaces>, over: impl FnOnce(&Outcome, &mut App) + 'static, cx: &mut App) {
        if !self.can_undo() {
            return;
        }
        let Some(Undo { root, jobs }) = self.undo.take() else { return };
        let (this, all) = (self.clone(), jobs.clone());
        self.run(
            root.clone(),
            jobs,
            surfaces,
            |_| (),
            cx,
            move |mut outcome, done, cx| {
                outcome.undo = true;
                let done: HashSet<&str> = done.iter().map(|(job, _)| &*job.rel).collect();
                let jobs: Vec<Job> = all.into_iter().filter(|job| !done.contains(&*job.rel)).collect();
                if !jobs.is_empty() {
                    *this.undo.borrow_mut() = Some(Undo { root, jobs });
                }
                over(&outcome, cx);
            },
        );
    }

    fn run(&self, root: PathBuf, jobs: Vec<Job>, surfaces: Entity<Surfaces>, say: impl Fn(Value) + 'static, cx: &mut App, over: impl FnOnce(Outcome, Vec<(Job, Job)>, &mut App) + 'static) {
        if self.stop.borrow().is_some() {
            return say(json!({ "error": "One replace is still running." }));
        }
        let stop = Arc::new(AtomicBool::new(false));
        *self.stop.borrow_mut() = Some(stop.clone());
        let running = self.stop.clone();
        cx.spawn(async move |cx| {
            let mut run = Run { root, surfaces, stop, outcome: Outcome { of: jobs.len(), ..Default::default() }, done: Vec::new() };
            for some in jobs.chunks(AT_ONCE) {
                if run.stop.load(Ordering::Relaxed) {
                    break;
                }
                run.some(some, cx).await;
                say(json!({ "done": run.done.len() + run.outcome.left.len(), "of": jobs.len() }));
            }
            let Run { mut outcome, done, .. } = run;
            outcome.files = done.len();
            outcome.places = done.iter().map(|(job, _)| job.edits.len()).sum();
            outcome.stopped = done.len() + outcome.left.len() < outcome.of;
            cx.update(|cx| {
                running.take();
                over(outcome, done, cx);
            });
        })
        .detach();
    }
}

/// What a document says, and `None` when it only changed.
type Heard = async_channel::Receiver<Option<SyncEvent>>;

struct Run {
    root: PathBuf,
    surfaces: Entity<Surfaces>,
    stop: Arc<AtomicBool>,
    outcome: Outcome,
    /// What was done, and what undoes it.
    done: Vec<(Job, Job)>,
}

impl Run {
    async fn some(&mut self, jobs: &[Job], cx: &mut AsyncApp) {
        // what is typed counts, in a file that seems saved too
        cx.update(|cx| {
            let window = self.surfaces.read(cx).window();
            window.map(|window| window.update(cx, |_, window, cx| self.surfaces.update(cx, |s, cx| s.absorb_typed(window, cx))))
        });
        let open = cx.update(|cx| self.surfaces.read(cx).docs().read(cx).paths(cx));
        let (root, stop, own) = (self.root.clone(), self.stop.clone(), jobs.to_vec());
        let wrote = cx.background_executor().spawn(async move {
            let open: HashMap<PathBuf, String> = open.into_iter().filter_map(|path| Some((real_path(Path::new(&path))?, path))).collect();
            let guard = guard();
            let write = |job: Job| match real_path(&job.path).and_then(|real| open.get(&real)) {
                Some(path) => (job, Err(Some(path.clone()))),
                None if stop.load(Ordering::Relaxed) => (job, Err(None)),
                None => {
                    let done = gate(&root, &guard, &job.path).map_err(str::to_owned).and_then(|target| stage(target, &job)?.commit());
                    (job, Ok(done))
                }
            };
            own.into_iter().map(write).collect::<Vec<_>>()
        });
        for (job, wrote) in wrote.await {
            let done = match wrote {
                Ok(done) => done,
                Err(Some(path)) if !self.stop.load(Ordering::Relaxed) => self.in_document(&path, &job, cx).await,
                Err(_) => continue, // it was stopped
            };
            match done {
                Ok(back) => self.done.push((job, back)),
                Err(why) => self.outcome.left.push((job.rel, why)),
            }
        }
    }

    /// Does `job` to a file that is open: in a tab, or only in the core, which keeps unsaved text.
    async fn in_document(&mut self, path: &str, job: &Job, cx: &mut AsyncApp) -> Result<Job, String> {
        let (doc, ours) = cx.update(|cx| {
            self.surfaces.update(cx, |s, cx| match s.docs().read(cx).get(path, cx) {
                Some(doc) => (doc, false),
                None => (s.document(path, 0, cx), true),
            })
        });
        let done = self.change(&doc, job, cx).await;
        if ours {
            cx.update(|cx| doc.update(cx, |d, cx| d.act(cx, |s| s.close_tab(0, false))));
        }
        done
    }

    async fn change(&mut self, doc: &Entity<Document>, job: &Job, cx: &mut AsyncApp) -> Result<Job, String> {
        let (tell, heard) = async_channel::unbounded();
        let changed = tell.clone();
        let _events = cx.update(|cx| [cx.subscribe(doc, move |_, event: &SyncEvent, _| drop(tell.try_send(Some(event.clone())))), cx.observe(doc, move |_, _| drop(changed.try_send(None)))]);
        let look = |cx: &mut AsyncApp| cx.read_entity(doc, |d, _| (d.sync().is_open(), d.sync().refused().map(str::to_owned)));
        while let (false, refused) = look(cx) {
            if let Some(why) = refused {
                return Err(why);
            }
            self.next(&heard, cx).await.ok_or(NO_ANSWER)?;
        }
        let (text, dirty) = cx.read_entity(doc, |d, _| {
            let sync = d.sync();
            match () {
                () if sync.conflict() => Err("it changed on disk, and has unsaved changes"),
                () if sync.readonly() => Err("it is read-only"),
                () => Ok((sync.text().clone(), sync.dirty())),
            }
        })?;
        let (root, own, was) = (self.root.clone(), job.clone(), text.clone());
        let back = cx.background_executor().spawn(async move {
            let target = gate(&root, &guard(), &own.path)?;
            // (one that is saved has to be so again: the disk must have the same text)
            if !dirty && !target.has(&own.was) {
                return Err(CHANGED);
            }
            own.run(was.to_string().as_bytes()).map(|(_, back)| back)
        });
        let back = back.await?;
        while heard.try_recv().is_ok() {} // of before
        let save = cx.update(|cx| {
            doc.update(cx, |d, cx| {
                d.act(cx, |s| {
                    if *s.text() != text || s.dirty() != dirty || s.conflict() {
                        return Err(CHANGED);
                    }
                    let ops = job.edits.iter().map(|edit| Op::new(edit.at, edit.old.len(), edit.new.clone())).collect();
                    let view = s.add_view();
                    s.end_burst(); // one step of its own for the undo
                    let took = s.local_edit(view, ops, Instant::now());
                    s.end_burst();
                    s.remove_view(view);
                    if took { Ok(if dirty { None } else { s.save_op() }) } else { Err("it cannot be edited") }
                })
            })
        })?;
        if let Some(why) = self.settles(doc, save, &heard, cx).await {
            self.outcome.unsaved.push((job.rel.clone(), why));
        }
        Ok(back)
    }

    /// Waits until the core has the edit, and has saved it if it is to. Why it has not, if so.
    async fn settles(&mut self, doc: &Entity<Document>, save: Option<u64>, heard: &Heard, cx: &mut AsyncApp) -> Option<String> {
        while save.is_some() || !cx.read_entity(doc, |d, _| d.sync().settled()) {
            match self.next(heard, cx).await {
                Some(Some(SyncEvent::OpOver { op, end })) if Some(op) == save => {
                    return match end {
                        OpEnd::Done(_) => None,
                        OpEnd::Conflict => Some("it changed on disk".into()),
                        OpEnd::Failed(why) => Some(why),
                    };
                }
                Some(Some(SyncEvent::Failed(why))) if save.is_none() => return Some(why),
                Some(_) => {}
                None => return Some(NO_ANSWER.into()),
            }
        }
        None
    }

    /// `None`: the core does not answer, and nothing more is asked of it.
    async fn next(&mut self, heard: &Heard, cx: &mut AsyncApp) -> Option<Option<SyncEvent>> {
        let next = heard.recv().with_timeout(ANSWERS, cx.background_executor()).await.ok().and_then(Result::ok);
        if next.is_none() {
            self.stop.store(true, Ordering::Relaxed);
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{
        look::Look,
        surfaces::tests::{Desk, file},
    };

    /// A project's files, some of them open in tabs, and its search.
    struct Bench {
        desk: Desk,
        look: Look,
        replace: Replace,
        root: PathBuf,
        _dir: tempfile::TempDir,
        ended: Rc<RefCell<Option<(Tone, String)>>>,
    }

    impl Bench {
        fn new(files: &[(&str, &str)], open: &[&str]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            for (name, text) in files {
                fs::write(root.join(name), text).unwrap();
            }
            let look = Look::default();
            let mut this = Self { desk: Desk::new(), replace: Replace::new(look.plan.clone()), look, root, _dir: dir, ended: Rc::default() };
            let tabs: Vec<Value> = open.iter().enumerate().map(|(i, name)| file(6 + i as u64, &this.path(name), "file")).collect();
            this.desk.state(json!(tabs));
            for i in 0..open.len() {
                this.desk.with(|s, window, cx| s.mount(6 + i as u64, window, cx));
            }
            this.desk.serve();
            this
        }

        fn path(&self, name: &str) -> String {
            self.root.join(name).to_str().unwrap().into()
        }

        fn disk(&self, name: &str) -> String {
            fs::read_to_string(self.root.join(name)).unwrap()
        }

        /// The number of the plan to replace `foo` by `with`, and where there is one.
        fn search(&mut self, with: &str) -> (u64, Vec<String>) {
            let (found, finds) = async_channel::unbounded();
            let request = json!({"type": "search", "root": self.root, "text": "foo", "replace": with});
            let surfaces = self.desk.surfaces.clone();
            self.desk.cx.update(|cx| self.look.ask(request, found, Some(surfaces), cx));
            self.desk.cx.run_until_parked();
            let said: Vec<Value> = std::iter::from_fn(|| finds.try_recv().ok()).map(|text| serde_json::from_str(&text).unwrap()).collect();
            let hits = |file: &Value| file["hits"].as_array().unwrap().iter().map(|hit| format!("{}:{}:{}", file["rel"].as_str().unwrap(), hit["line"], hit["column"])).collect::<Vec<_>>();
            let named = said.iter().filter_map(|some| some["files"].as_array()).flatten().flat_map(hits).collect();
            (said.last().unwrap()["plan"].as_u64().unwrap(), named)
        }

        /// What it answers at its end, and all that was sent to the core for it.
        fn ask(&mut self, request: Value) -> (Value, Vec<Value>) {
            let (tell, told) = async_channel::unbounded();
            let (surfaces, ended) = (self.desk.surfaces.clone(), self.ended.clone());
            self.desk.cx.update(|cx| self.replace.ask(request, tell, surfaces, move |outcome, _| *ended.borrow_mut() = Some(outcome.says()), cx));
            let sent = self.desk.serve();
            let last = std::iter::from_fn(|| told.try_recv().ok()).last().map_or(Value::Null, |text| serde_json::from_str(&text).unwrap());
            (last, sent)
        }

        fn undo(&mut self) -> Vec<Value> {
            let (surfaces, ended) = (self.desk.surfaces.clone(), self.ended.clone());
            self.desk.cx.update(|cx| self.replace.undo(surfaces, move |outcome, _| *ended.borrow_mut() = Some(outcome.says()), cx));
            self.desk.serve()
        }

        fn said(&self) -> String {
            self.ended.borrow_mut().take().map(|(_, said)| said).unwrap_or_default()
        }
    }

    fn sent(sent: &[Value], kind: &str) -> Vec<Value> {
        sent.iter().map(|m| m["command"].clone()).filter(|command| command["type"] == kind).collect()
    }

    #[test]
    fn what_is_open_is_changed_there_and_the_rest_on_disk_and_undo_puts_all_back() {
        let mut bench = Bench::new(&[("closed.rs", "foo\r\n"), ("saved.rs", "a foo foo\n"), ("typed.rs", "foo\n")], &["saved.rs", "typed.rs"]);
        let (saved, typed) = (bench.path("saved.rs"), bench.path("typed.rs"));
        bench.desk.types_in(&typed);
        bench.desk.serve();
        let (plan, places) = bench.search("barn");
        assert_eq!(places, ["closed.rs:1:1", "saved.rs:1:3", "saved.rs:1:7", "typed.rs:1:6"], "what is typed counts");
        let (told, commands) = bench.ask(json!({"plan": plan, "out": []}));
        assert_eq!((&told["places"], &told["files"], &told["left"]), (&json!(4), &json!(3), &json!([])));
        assert_eq!([bench.disk("closed.rs"), bench.disk("saved.rs"), bench.disk("typed.rs")], ["barn\r\n", "a barn barn\n", "foo\n"]);
        assert_eq!((bench.desk.text(&saved), bench.desk.dirty(&saved)), ("a barn barn\n".into(), false));
        assert_eq!((bench.desk.text(&typed), bench.desk.dirty(&typed)), ("zero barn\n".into(), true), "it stays unsaved");
        let edits = sent(&commands, "doc_edit");
        assert_eq!((edits.len(), sent(&commands, "doc_save").len()), (2, 1), "one step for each, and one save");
        assert_eq!(bench.said(), "Replaced 4 places in 3 files.");

        let (again, _) = bench.ask(json!({"plan": plan, "out": []}));
        assert_eq!((&again["places"], bench.said()), (&json!(0), "Nothing was replaced.".into()), "it is done once");
        assert!(bench.replace.can_undo(), "and that is no other replace");
        bench.undo();
        assert_eq!([bench.disk("closed.rs"), bench.disk("saved.rs"), bench.disk("typed.rs")], ["foo\r\n", "a foo foo\n", "foo\n"]);
        assert_eq!((bench.desk.text(&saved), bench.desk.dirty(&saved)), ("a foo foo\n".into(), false));
        assert_eq!((bench.desk.text(&typed), bench.desk.dirty(&typed)), ("zero foo\n".into(), true));
        assert_eq!((bench.said(), bench.replace.can_undo()), ("Put back 4 places in 3 files.".into(), false));
    }

    #[test]
    fn what_changed_since_is_left_as_it_is_and_named() {
        let all = ["closed.rs", "disk.rs", "fine.rs", "mine.rs", "read.rs"];
        let mut bench = Bench::new(&all.map(|name| (name, "foo\n")), &["disk.rs", "mine.rs", "read.rs"]);
        let read = bench.path("read.rs");
        let (plan, _) = bench.search("bar");
        fs::write(bench.root.join("closed.rs"), "foo, too\n").unwrap();
        fs::write(bench.root.join("disk.rs"), "foo, too\n").unwrap();
        let mine = bench.path("mine.rs");
        bench.desk.types_in(&mine);
        // (as when the core says it only once it is opened again)
        bench.desk.texts.values_mut().last().unwrap().readonly = true;
        bench.desk.with(|s, _, cx| {
            s.on_link_lost(cx);
            s.on_link_up(true, cx);
        });
        bench.desk.serve();
        let (told, commands) = bench.ask(json!({"plan": plan, "out": []}));
        let left: Vec<_> = told["left"].as_array().unwrap().iter().map(|one| (one[0].as_str().unwrap(), one[1].as_str().unwrap())).collect();
        assert_eq!(left, [("closed.rs", CHANGED), ("disk.rs", CHANGED), ("mine.rs", CHANGED), ("read.rs", "it is read-only")]);
        assert_eq!((told["files"].clone(), sent(&commands, "doc_edit").len()), (json!(1), 0));
        assert_eq!(all.map(|name| bench.disk(name)), ["foo, too\n", "foo, too\n", "bar\n", "foo\n", "foo\n"]);
        assert_eq!((bench.desk.text(&mine), bench.desk.text(&read)), ("zero foo\n".into(), "foo\n".into()));
        let said = bench.said();
        assert!(said.starts_with("Replaced 1 place in 1 file. Left as they are: closed.rs (it changed meanwhile),") && said.ends_with(" and 1 more."), "{said}");

        // the undo leaves alone what was changed after the replace, and can be asked for again
        fs::write(bench.root.join("fine.rs"), "bar!\n").unwrap();
        bench.undo();
        assert_eq!((bench.disk("fine.rs"), bench.said(), bench.replace.can_undo()), ("bar!\n".into(), "Nothing was put back. Left as it is: fine.rs (it changed meanwhile).".into(), true));
        fs::write(bench.root.join("fine.rs"), "bar\n").unwrap();
        bench.undo();
        assert_eq!((bench.disk("fine.rs"), bench.replace.can_undo()), ("foo\n".into(), false));
    }

    #[test]
    fn a_text_only_the_core_has_open_is_changed_there() {
        let mut bench = Bench::new(&[("a.rs", "foo\n"), ("b.rs", "foo\n")], &["a.rs"]);
        let (a, b) = (bench.path("a.rs"), bench.path("b.rs"));
        let row = |id: u64, path: &str, dirty: bool| json!({"id": id, "path": path, "rev": 1, "saved_rev": u64::from(!dirty), "dirty": dirty, "tabs": []});
        bench.desk.hear(json!({"type": "state.delta", "version": 2, "sections": {"docs": {"docs": [row(3, &a, false), row(4, &b, false)]}}}));
        let (plan, _) = bench.search("bar");
        let (told, commands) = bench.ask(json!({"plan": plan, "out": []}));
        assert_eq!((told["files"].clone(), bench.disk("b.rs")), (json!(2), "bar\n".into()));
        let of_b: Vec<_> = commands.iter().map(|m| &m["command"]).filter(|c| c["path"] == *b || c["doc_id"] == 4).map(|c| c["type"].as_str().unwrap()).collect();
        assert_eq!(of_b, ["doc_open", "doc_edit", "doc_save", "doc_close"]);
    }

    #[test]
    fn only_what_is_asked_for_is_done_and_only_by_the_last_search() {
        let mut bench = Bench::new(&[("a.rs", "foo foo foo\n"), ("b.rs", "foo\n")], &[]);
        let (old, _) = bench.search("x");
        let (plan, _) = bench.search("barn");
        assert!(bench.ask(json!({"plan": old, "out": []})).0["error"].as_str().unwrap().contains("another search"));
        let (told, _) = bench.ask(json!({"plan": plan, "out": ["a.rs:1:5"], "only": "/a.rs"}));
        assert_eq!((bench.disk("a.rs"), bench.disk("b.rs"), told["moved"].clone()), ("barn foo barn\n".into(), "foo\n".into(), json!({"a.rs:1:5": 6, "a.rs:1:9": 10})));
        // the next replace is another: the undo is of that
        bench.ask(json!({"plan": plan, "out": [], "only": "b.rs:1:1"}));
        bench.undo();
        assert_eq!((bench.disk("a.rs"), bench.disk("b.rs")), ("barn foo barn\n".into(), "foo\n".into()));
    }

    #[test]
    fn it_stops_where_it_is_and_a_core_that_is_silent_stops_it() {
        let names: Vec<String> = (0..AT_ONCE + 4).map(|i| format!("{i:02}.rs")).collect();
        let files: Vec<(&str, &str)> = names.iter().map(|name| (&**name, "foo\n")).collect();
        let mut bench = Bench::new(&files, &["03.rs"]);
        let (plan, _) = bench.search("bar");
        let (tell, told) = async_channel::unbounded();
        let (surfaces, ended) = (bench.desk.surfaces.clone(), bench.ended.clone());
        let ask = |bench: &mut Bench, request: Value, tell: Finds, surfaces: Entity<Surfaces>| {
            let ended = ended.clone();
            bench.desk.cx.update(|cx| bench.replace.ask(request, tell, surfaces, move |outcome, _| *ended.borrow_mut() = Some(outcome.says()), cx));
        };
        ask(&mut bench, json!({"plan": plan, "out": []}), tell.clone(), surfaces.clone());
        bench.desk.cx.run_until_parked(); // it waits for the core's word on 03.rs
        let (other, refused) = async_channel::unbounded();
        ask(&mut bench, json!({"plan": plan, "out": []}), other, surfaces.clone());
        assert!(refused.try_recv().unwrap().contains("still running"));
        ask(&mut bench, json!({"stop": true}), tell, surfaces);
        bench.desk.serve();
        assert_eq!(told.try_recv().map(|said| serde_json::from_str::<Value>(&said).unwrap()), Ok(json!({"done": AT_ONCE, "of": AT_ONCE + 4})));
        assert_eq!(bench.said(), format!("Replaced {AT_ONCE} places in {AT_ONCE} files. It was stopped: 4 files not reached."));
        assert_eq!((bench.disk("03.rs"), bench.disk("19.rs")), ("bar\n".into(), "foo\n".into()));

        // 03.rs is changed here, and nobody says whether the core has it
        let (surfaces, over) = (bench.desk.surfaces.clone(), bench.ended.clone());
        bench.desk.cx.update(|cx| bench.replace.undo(surfaces, move |outcome, _| *over.borrow_mut() = Some(outcome.says()), cx));
        bench.desk.cx.run_until_parked();
        bench.desk.cx.advance_clock(ANSWERS * 2);
        bench.desk.cx.run_until_parked();
        let said = bench.said();
        assert!(said.ends_with(&format!("Changed but not saved: 03.rs ({NO_ANSWER}).")), "{said}");
    }
}
