//! Replacing what the project's search found, and the one Undo after it (`replace()` of the `deckhand`
//! module, which only the user's own press gets here).
//!
//! - `{plan, out, only}`: does what the search with that `plan` found ([`crate::look`]), but for the places
//!   named in `out`; `only`: that one place or file ([`Plan::jobs`] has the names). It answers `{done, of}`
//!   in files as it goes on, then `{over: true, places, files, left: [[file, why]], moved: {place: column}}`, or `{error}`.
//! - `{stop: true}`: what runs stops after the file it is at, for which it waits no more, and says so in its
//!   own answer.
//!
//! A file that is open is changed as the user would change it, in one step of its undo: one that was saved
//! is saved again, one that was not stays unsaved. Any other is written by [`stage`] and [`Staged::commit`].
//! Either way [`gate`] says whether it may be, only the very text that was searched is changed, and what
//! cannot be is left as it is and named.
//!
//! The Undo is the same the other way round, of the last replace. It keeps the replaced texts and those in
//! their place, [`deckhand_find::replace::UNDO_MAX`] at most, until the next replace or the window's end.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use deckhand_editor::{
    doc_store::{Document, OpenDoc},
    doc_sync::{DocSync, OpEnd, SyncEvent},
    ops::Op,
    settings::Tidy,
};
use deckhand_find::{
    Edit, Job, gate,
    guard::BESIDE,
    replace::{CHANGED, Moved, Staged},
    stage,
};
use deckhand_kit::Tone;
use deckhand_shell::Finds;
use gpui_kit::{App, AppContext as _, AsyncApp, Entity, FutureExt as _, component::input::Rope};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    look::{Planned, guard},
    surfaces::Surfaces,
};

/// So many files are made ready at once, and then each is swapped with the old one.
const AT_ONCE: usize = 16;
/// The core has this long to do a file that is open. It does at once, unless it is gone.
const ANSWERS: Duration = Duration::from_secs(10);
/// So many files are named in a message.
const NAMED: usize = 3;
const NO_ANSWER: &str = "Deckhand's background core does not answer";
const STOPPED: &str = "it was stopped before Deckhand's core had answered";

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
            // (where another text of a file is kept is told of every one)
            let (kept, others): (Vec<_>, Vec<_>) = files.iter().partition(|(_, why)| why.contains(BESIDE));
            let more = others.len().saturating_sub(NAMED);
            let named: Vec<String> = kept.iter().chain(others.iter().take(NAMED)).map(|(rel, why)| format!("{rel} ({why})")).collect();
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
    /// While one runs: closed, it stops.
    stop: Rc<RefCell<Option<Tell>>>,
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
                stop.close();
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
        let (stop, heard) = async_channel::unbounded();
        *self.stop.borrow_mut() = Some(stop.clone());
        let running = self.stop.clone();
        cx.spawn(async move |cx| {
            // (a file saved by itself between the look and the edit would be another to the replace)
            cx.update(|cx| surfaces.update(cx, |s, cx| s.hold_saves(true, cx)));
            let held = surfaces.clone();
            let mut run = Run { root, surfaces, stop, heard, until: cx.background_executor().now(), outcome: Outcome { of: jobs.len(), ..Default::default() }, done: Vec::new() };
            for some in jobs.chunks(AT_ONCE) {
                if run.stop.is_closed() {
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
                held.update(cx, |s, cx| s.hold_saves(false, cx));
                over(outcome, done, cx);
            });
        })
        .detach();
    }
}

/// Where it is told what a document says, and `None` when that only changed.
type Tell = async_channel::Sender<Option<SyncEvent>>;

struct Run {
    root: PathBuf,
    surfaces: Entity<Surfaces>,
    /// Closed: it is to stop, and waits for nothing.
    stop: Tell,
    heard: async_channel::Receiver<Option<SyncEvent>>,
    /// The file it is at is not waited for longer.
    until: Instant,
    outcome: Outcome,
    /// What was done, and what undoes it.
    done: Vec<(Job, Job)>,
}

/// What became of a file nobody seems to have open.
enum Went {
    Over(Result<Job, String>),
    /// It is open after all: the window's name for it.
    Open(String),
    Stopped,
}

/// Edits a document that still says `from` and is `dirty` or not, as one step of its own for the undo, and
/// asks to save it. What it says then, and the save's number.
fn edit(doc: &Entity<Document>, (from, dirty): (&Rope, bool), edits: &[Edit], saves: bool, cx: &mut AsyncApp) -> Result<(Rope, Option<u64>), &'static str> {
    let edit = |s: &mut DocSync| {
        if s.text() != from || s.dirty() != dirty || s.conflict() {
            return Err(CHANGED);
        }
        let ops = edits.iter().map(|edit| Op::new(edit.at, edit.old.len(), &*edit.new)).collect();
        let view = s.add_view();
        s.end_burst();
        let took = s.replace_edit(view, ops, Instant::now());
        s.end_burst();
        s.remove_view(view);
        if took { Ok((s.text().clone(), if saves { s.save_op(Some(Tidy::default())) } else { None })) } else { Err("it cannot be edited") }
    };
    cx.update(|cx| doc.update(cx, |d, cx| d.act(cx, edit)))
}

/// The window's name of each file that is open, by where it is. Not on the window's thread.
fn by_place(open: Vec<OpenDoc>) -> HashMap<PathBuf, String> {
    open.into_iter().filter_map(|file| Some((file.place()?, file.name))).collect()
}

impl Run {
    /// The files that are open now. `None`: nobody knows, and nothing more is done. What is typed counts, in
    /// a file that seems saved too.
    fn open_files(&self, cx: &mut AsyncApp) -> Option<Vec<OpenDoc>> {
        let open = cx.update(|cx| {
            let window = self.surfaces.read(cx).window();
            window.map(|window| window.update(cx, |_, window, cx| self.surfaces.update(cx, |s, cx| s.absorb_typed(window, cx))));
            self.surfaces.read(cx).docs().read(cx).open_files(cx)
        });
        if open.is_none() {
            self.stop.close();
        }
        open
    }

    async fn some(&mut self, jobs: &[Job], cx: &mut AsyncApp) {
        let Some(open) = self.open_files(cx) else { return self.unanswered(jobs) };
        let (root, stop, own) = (self.root.clone(), self.stop.clone(), jobs.to_vec());
        let staged = cx.background_executor().spawn(async move {
            let (open, guard) = (by_place(open), guard());
            let stage = |job: &Job| stage(gate(&root, &guard, &job.path)?, job);
            let wanted = |job: &Job| !job.typed && !open.contains_key(&job.path) && !stop.is_closed();
            own.into_iter().map(|job| (wanted(&job).then(|| stage(&job)), job)).collect::<Vec<_>>()
        });
        for (staged, job) in staged.await {
            // whoever opened it since has it: that is asked right before each is swapped
            let open = self.open_files(cx);
            let (stop, silent, path, typed) = (self.stop.clone(), open.is_none(), job.path.clone(), job.typed);
            let went = cx.background_executor().spawn(async move {
                match (by_place(open.unwrap_or_default()).remove(&path), staged) {
                    _ if stop.is_closed() => Went::Stopped,
                    (Some(name), _) => Went::Open(name),
                    (None, Some(staged)) => Went::Over(staged.and_then(Staged::commit)),
                    (None, None) if typed => Went::Over(Err("its unsaved text is gone".into())),
                    (None, None) => Went::Over(Err(CHANGED.into())), // it was closed just now
                }
            });
            let done = match went.await {
                _ if silent => Err(NO_ANSWER.into()),
                Went::Over(done) => done,
                Went::Open(name) => self.in_document(&name, &job, cx).await,
                Went::Stopped => continue,
            };
            match done {
                Ok(back) => self.done.push((job, back)),
                Err(why) => self.outcome.left.push((job.rel, why)),
            }
        }
    }

    fn unanswered(&mut self, jobs: &[Job]) {
        self.outcome.left.extend(jobs.iter().map(|job| (job.rel.clone(), NO_ANSWER.to_owned())));
    }

    /// Does `job` to a file that is open: in a tab, or only in the core, which keeps unsaved text.
    async fn in_document(&mut self, name: &str, job: &Job, cx: &mut AsyncApp) -> Result<Job, String> {
        self.until = cx.background_executor().now() + ANSWERS;
        #[cfg(all(test, unix))]
        tests::TURNS.set(tests::TURNS.get() + 1);
        let known = cx.update(|cx| self.surfaces.read(cx).docs().read(cx).get(name, cx));
        let ours = known.is_none();
        let doc = match known {
            Some(doc) => doc,
            None => {
                // (to open it is to read it, and its path may lead elsewhere by now)
                let (root, path) = (self.root.clone(), job.path.clone());
                self.waits(async move { gate(&root, &guard(), &path).map(drop) }, cx).await??;
                cx.update(|cx| self.surfaces.update(cx, |s, cx| s.document(name, 0, cx)))
            }
        };
        let done = self.change(&doc, ours, job, cx).await;
        if ours {
            cx.update(|cx| doc.update(cx, |d, cx| d.act(cx, |s| s.close_tab(0, false))));
        }
        done
    }

    async fn change(&mut self, doc: &Entity<Document>, ours: bool, job: &Job, cx: &mut AsyncApp) -> Result<Job, String> {
        let (tell, changed) = (self.stop.clone(), self.stop.clone());
        let _events = cx.update(|cx| [cx.subscribe(doc, move |_, event: &SyncEvent, _| drop(tell.try_send(Some(event.clone())))), cx.observe(doc, move |_, _| drop(changed.try_send(None)))]);
        // which file it is the core says: the path it was opened by may lead to another by now
        let row = |run: &Self, cx: &mut AsyncApp| cx.update(|cx| run.surfaces.read(cx).docs().read(cx).row(doc, cx).cloned());
        let place = loop {
            let (open, refused) = cx.read_entity(doc, |d, _| (d.sync().is_open(), d.sync().refused().map(str::to_owned)));
            if let Some(why) = refused {
                return Err(why);
            }
            match row(self, cx) {
                Some(row) if open => break row.path,
                _ => drop(self.next(cx).await?),
            }
        };
        if Path::new(&place) != job.path {
            return Err(CHANGED.into());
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
        let back = async move {
            let target = gate(&root, &guard(), &own.path)?;
            // (one that is saved has to be so again: the disk must have the same text)
            if !dirty && !target.has(&own.was) {
                return Err(CHANGED);
            }
            own.run(was.to_string().as_bytes()).map(|(_, back)| back)
        };
        let mut back = self.waits(back, cx).await??;
        // what was never on the disk does not get there by us, now or when this is undone
        let saves = !dirty && !job.typed;
        back.typed = !saves;
        while self.heard.try_recv().is_ok() {} // of before
        let (made, save) = edit(doc, (&text, dirty), &job.edits, saves, cx)?;
        if let Some(why) = self.settles(doc, save, cx).await {
            // a text that nobody would ever see is not left behind: ours is taken back
            let nobodys = ours && row(self, cx).is_none_or(|row| row.tabs.is_empty()) && cx.read_entity(doc, |d, _| d.sync().tabs().all(|tab| tab == 0));
            if saves && nobodys && !self.stop.is_closed() && edit(doc, (&made, true), &back.edits, false, cx).is_ok() {
                // (the core has it for unsaved until it is saved once more, as the disk has it. What another wrote in
                // it stays as it is)
                let settled = self.settles(doc, None, cx).await.is_none();
                let save = cx.update(|cx| doc.update(cx, |d, cx| d.act(cx, |s| if settled && *s.text() == text { s.save_op(Some(Tidy::default())) } else { None })));
                let clean = save.is_some() && self.settles(doc, save, cx).await.is_none();
                return Err(if clean { why } else { format!("{why}; it stays open with unsaved text") });
            }
            self.outcome.unsaved.push((job.rel.clone(), why));
        }
        Ok(back)
    }

    /// Waits until the core has the edit, and has saved it if it is to. Why it has not, if so.
    async fn settles(&mut self, doc: &Entity<Document>, save: Option<u64>, cx: &mut AsyncApp) -> Option<String> {
        while save.is_some() || !cx.read_entity(doc, |d, _| d.sync().settled()) {
            match self.next(cx).await {
                Ok(Some(SyncEvent::OpOver { op, end })) if Some(op) == save => {
                    return match end {
                        OpEnd::Done(_) => None,
                        OpEnd::Conflict => Some("it changed on disk".into()),
                        OpEnd::Failed(why) => Some(why),
                    };
                }
                Ok(Some(SyncEvent::Failed(why))) if save.is_none() => return Some(why),
                Ok(_) => {}
                Err(why) => return Some(why.into()),
            }
        }
        None
    }

    /// What `work` comes to, which reads the disk. No longer than the core is waited for, and not once it is
    /// stopped: nothing is changed after that.
    async fn waits<T: Send + 'static>(&mut self, work: impl Future<Output = T> + Send + 'static, cx: &mut AsyncApp) -> Result<T, &'static str> {
        let (tell, (done, made)) = (self.stop.clone(), async_channel::bounded(1));
        let _work = cx.background_executor().spawn(async move {
            let _ = done.try_send(work.await);
            let _ = tell.try_send(None);
        });
        loop {
            self.next(cx).await?;
            if let Ok(made) = made.try_recv() {
                if self.stop.is_closed() {
                    return Err(STOPPED);
                }
                // (what is ready is heard before the clock is)
                if cx.background_executor().now() >= self.until {
                    self.stop.close();
                    return Err(NO_ANSWER);
                }
                return Ok(made);
            }
        }
    }

    /// `Err`: the user stopped it, or the core does not answer, and nothing more is asked of it.
    async fn next(&mut self, cx: &mut AsyncApp) -> Result<Option<SyncEvent>, &'static str> {
        let left = self.until.saturating_duration_since(cx.background_executor().now());
        let next = self.heard.recv().with_timeout(left, cx.background_executor()).await;
        next.map_or_else(|_| Err(NO_ANSWER), |heard| heard.or(Err(STOPPED))).inspect_err(|_| _ = self.stop.close())
    }
}

#[cfg(all(test, unix))] // (elsewhere no file is replaced)
mod tests {
    use std::fs;

    use super::*;
    use crate::{
        look::Look,
        surfaces::tests::{Desk, Text, file},
    };

    thread_local! {
        /// How many open files' turns have come, whose time then runs.
        pub static TURNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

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

        /// As [`Self::ask`] does it; the file at `path` is opened as soon as it `is_time`.
        fn opened_when(&mut self, is_time: impl Fn(&Self) -> bool, request: Value, path: &str) -> Vec<Value> {
            let (tell, _told) = async_channel::unbounded();
            let (surfaces, ended) = (self.desk.surfaces.clone(), self.ended.clone());
            self.desk.cx.update(|cx| self.replace.ask(request, tell, surfaces, move |outcome, _| *ended.borrow_mut() = Some(outcome.says()), cx));
            while !is_time(self) {
                assert!(self.desk.cx.background_executor().tick(), "it goes on");
            }
            self.desk.cx.update(|cx| self.desk.surfaces.update(cx, |s, cx| drop(s.document(path, 0, cx))));
            self.desk.serve()
        }

        /// How many files of ours lie beside the project's.
        fn beside(&self) -> usize {
            fs::read_dir(&self.root).unwrap().filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().starts_with(BESIDE)).count()
        }

        /// What the user does in the file's tab, or in the document that is open for none.
        fn acts(&mut self, name: &str, act: impl FnOnce(&mut DocSync)) {
            let path = self.path(name);
            self.desk.with(|s, _, cx| s.docs().read(cx).get(&path, cx).unwrap().update(cx, |d, cx| d.act(cx, act)));
            self.desk.serve();
        }

        fn types(&mut self, name: &str, text: &str) {
            self.acts(name, |s| {
                let view = s.add_view();
                assert!(s.local_edit(view, vec![Op::new(0, s.text().len(), text)], Instant::now()));
                s.remove_view(view);
            });
        }

        fn saves(&mut self, name: &str) {
            self.acts(name, DocSync::save);
        }

        fn closes(&mut self, name: &str, discard: bool) {
            self.acts(name, |s| {
                let tabs: Vec<u64> = s.tabs().collect();
                tabs.into_iter().for_each(|tab| s.close_tab(tab, discard));
            });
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
        let b = bench.path("b.rs");
        bench.desk.texts.insert(40, Text::new(&b, "foo\n", None));
        bench.desk.tell_docs();
        let (plan, _) = bench.search("bar");
        let (told, commands) = bench.ask(json!({"plan": plan, "out": []}));
        assert_eq!((told["files"].clone(), bench.disk("b.rs")), (json!(2), "bar\n".into()));
        let of_b: Vec<_> = commands.iter().map(|m| &m["command"]).filter(|c| c["path"] == *b || c["doc_id"] == 40).map(|c| c["type"].as_str().unwrap()).collect();
        assert_eq!(of_b, ["doc_open", "doc_edit", "doc_save", "doc_close"]);
    }

    /// Autosave is due in the middle of it: it waits, and what is typed in the file is saved after.
    #[test]
    fn nothing_is_saved_by_itself_while_files_are_replaced() {
        let mut bench = Bench::new(&[("closed.rs", "foo\n"), ("typed.rs", "foo\n")], &["typed.rs"]);
        let pause = deckhand_editor::settings::EditorSettings { autosave: deckhand_editor::settings::Autosave::Pause, ..Default::default() };
        bench.desk.cx.update(|cx| bench.desk.surfaces.update(cx, |_, cx| cx.set_global(pause)));
        bench.types("typed.rs", "foo x\n");
        let (plan, _) = bench.search("bar");
        let (tell, _told) = async_channel::unbounded();
        let (surfaces, ended) = (bench.desk.surfaces.clone(), bench.ended.clone());
        bench.desk.cx.update(|cx| bench.replace.ask(json!({ "plan": plan }), tell, surfaces, move |outcome, _| *ended.borrow_mut() = Some(outcome.says()), cx));
        while bench.disk("closed.rs") == "foo\n" {
            assert!(bench.desk.cx.background_executor().tick(), "it goes on");
        }
        bench.desk.cx.advance_clock(Duration::from_secs(5));
        let during = bench.desk.serve();
        assert_eq!((sent(&during, "doc_save").len(), bench.said().as_str()), (0, "Replaced 2 places in 2 files."), "{during:?}");
        bench.desk.cx.advance_clock(Duration::from_secs(5));
        assert_eq!(sent(&bench.desk.serve(), "doc_save").len(), 1);
    }

    /// A core that is another by then cannot open the file again: each try is news of the document, and none of
    /// them an answer. Autosave does not wait for more than one file's time.
    #[test]
    fn a_core_that_never_answers_holds_autosave_only_so_long() {
        let mut bench = Bench::new(&[("a.rs", "foo\n"), ("mine.rs", "one\n")], &["a.rs", "mine.rs"]);
        let pause = deckhand_editor::settings::EditorSettings { autosave: deckhand_editor::settings::Autosave::Pause, ..Default::default() };
        bench.desk.cx.update(|cx| bench.desk.surfaces.update(cx, |_, cx| cx.set_global(pause)));
        let (plan, _) = bench.search("bar");
        let (tell, _told) = async_channel::unbounded();
        let (surfaces, ended) = (bench.desk.surfaces.clone(), bench.ended.clone());
        bench.desk.cx.update(|cx| bench.replace.ask(json!({ "plan": plan }), tell, surfaces, move |outcome, _| *ended.borrow_mut() = Some(outcome.says()), cx));
        bench.desk.cx.run_until_parked(); // the edit is out
        let doc = bench.path("a.rs");
        let doc = bench.desk.with(|s, _, cx| s.docs().read(cx).get(&doc, cx).unwrap());
        for second in 0..ANSWERS.as_secs() + 1 {
            assert_eq!(bench.ended.borrow().is_some(), second >= ANSWERS.as_secs(), "{second}");
            bench.desk.cx.update(|cx| doc.update(cx, |_, cx| cx.notify()));
            bench.desk.cx.advance_clock(Duration::from_secs(1));
            bench.desk.cx.run_until_parked();
        }
        assert!(bench.said().contains(NO_ANSWER));
        bench.types("mine.rs", "two\n");
        bench.desk.cx.advance_clock(Duration::from_secs(5));
        assert_eq!(sent(&bench.desk.serve(), "doc_save").len(), 1);
    }

    /// Where the document of the file is, before the replace and between it and its undo.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Doc {
        Closed,
        Clean,
        Dirty,
        /// Typed in, and nobody shows it: only the core has it.
        DirtyInTheCore,
        /// Another opens it when the new file is written already.
        OpenedMeanwhile,
        /// Typed in, and saved by the user before the replace.
        SavedBefore,
        /// Typed in, and saved by the user after the replace.
        SavedAfter,
        SavedAfterAndClosed,
        Discarded,
    }

    /// The disk has `bar`, `foo` is typed or saved, and `bar` takes its place: so the disk may well have the
    /// very text that the undo is of.
    #[test]
    fn what_was_only_typed_never_reaches_the_disk_and_the_rest_is_put_back() {
        use Doc::*;
        const GONE: &str = "its unsaved text is gone";
        // the disk after the replace and after its undo; the document's text and whether it is unsaved, then
        type Row = (Doc, &'static str, &'static str, Option<(&'static str, bool)>, &'static str);
        let rows: [Row; 9] = [
            (Closed, "bar", "foo", None, ""),
            (Clean, "bar", "foo", Some(("foo", false)), ""),
            (Dirty, "bar", "bar", Some(("foo", true)), ""),
            (DirtyInTheCore, "foo", "foo", None, CHANGED),
            (OpenedMeanwhile, "bar", "foo", None, ""),
            (SavedBefore, "bar", "foo", Some(("foo", false)), ""),
            (Discarded, "bar", "bar", None, GONE),
            (SavedAfter, "bar", "bar", Some(("foo", true)), ""),
            (SavedAfterAndClosed, "bar", "bar", None, GONE),
        ];
        for (state, replaced, undone, doc, left) in rows {
            let typed = matches!(state, Dirty | SavedBefore | SavedAfter | SavedAfterAndClosed | Discarded);
            let shown = typed || state == Clean;
            let disk = if typed { "bar\n" } else { "foo\n" };
            let mut bench = Bench::new(&[("a.rs", disk), ("b.rs", "none\n")], if shown { &["a.rs"] } else { &[] });
            let path = bench.path("a.rs");
            if typed {
                bench.types("a.rs", "foo\n");
            }
            if state == DirtyInTheCore {
                bench.desk.texts.insert(40, Text::new(&path, "foo\n", Some("typed\n")));
                bench.desk.tell_docs();
            }
            let (plan, places) = bench.search("bar");
            assert_eq!(places, ["a.rs:1:1"], "{state:?}");
            if state == SavedBefore {
                bench.saves("a.rs");
            }
            let request = json!({"plan": plan, "out": []});
            if state == OpenedMeanwhile {
                let commands = bench.opened_when(|bench| bench.beside() > 0, request, &path);
                assert_eq!((sent(&commands, "doc_edit").len(), bench.desk.text(&path)), (1, "bar\n".into()), "it goes through the document");
            } else {
                bench.ask(request);
            }
            assert_eq!((bench.disk("a.rs"), bench.beside()), (format!("{replaced}\n"), 0), "{state:?}");
            let said = bench.said();
            if matches!(state, SavedAfter | SavedAfterAndClosed) {
                bench.saves("a.rs");
            }
            if matches!(state, SavedAfterAndClosed | Discarded | OpenedMeanwhile) {
                bench.closes("a.rs", state == Discarded);
            }
            bench.undo();
            assert_eq!((bench.disk("a.rs"), bench.beside()), (format!("{undone}\n"), 0), "{state:?}, undone");
            if let Some((text, dirty)) = doc {
                assert_eq!((bench.desk.text(&path), bench.desk.dirty(&path)), (format!("{text}\n"), dirty), "{state:?}");
            }
            let said = format!("{said} {}", bench.said());
            assert!(said.contains(left) && left.is_empty() != said.contains("Left as it is"), "{state:?}: {said}");
        }
    }

    /// However long the files before it take: whoever opened it has it.
    #[test]
    fn a_file_that_is_opened_while_another_is_written_is_changed_in_its_document() {
        let mut bench = Bench::new(&[("a.rs", "foo\n"), ("b.rs", "foo\n"), ("c.rs", "foo\n")], &[]);
        let (plan, _) = bench.search("bar");
        let last = bench.path("c.rs");
        let commands = bench.opened_when(|bench| bench.disk("a.rs") == "bar\n", json!({"plan": plan, "out": []}), &last);
        assert_eq!((sent(&commands, "doc_edit").len(), bench.desk.text(&last), bench.beside()), (1, "bar\n".into(), 0));
        assert_eq!((bench.disk("b.rs"), bench.disk("c.rs"), bench.said()), ("bar\n".into(), "bar\n".into(), "Replaced 3 places in 3 files.".into()));
    }

    /// The path of a file only the core has open leads to a secret by now: it is not even read.
    #[test]
    fn nothing_is_opened_by_a_path_that_leads_elsewhere_by_now() {
        let mut bench = Bench::new(&[("a.rs", "foo\n"), (".env", "foo\n")], &[]);
        bench.desk.texts.insert(40, Text::new(&bench.path("a.rs"), "foo\n", None));
        bench.desk.tell_docs();
        let (plan, places) = bench.search("bar");
        assert_eq!(places, ["a.rs:1:1"]);
        fs::remove_file(bench.root.join("a.rs")).unwrap();
        std::os::unix::fs::symlink(bench.root.join(".env"), bench.root.join("a.rs")).unwrap();
        let (told, commands) = bench.ask(json!({"plan": plan, "out": []}));
        assert_eq!((told["left"].as_array().unwrap().len(), sent(&commands, "doc_open"), bench.disk(".env")), (1, vec![], "foo\n".into()));
    }

    #[test]
    fn every_place_where_another_text_is_kept_is_told() {
        let left = |n: usize, why: &str| (format!("{n}.rs"), why.to_owned());
        let kept = |n: usize| left(n, &format!("{CHANGED}; another text of it is in {BESIDE}1-{n}"));
        let left: Vec<_> = (0..5).map(|n| left(n, CHANGED)).chain((5..10).map(kept)).collect();
        for undo in [false, true] {
            let (_, said) = Outcome { undo, of: 10, left: left.clone(), ..Default::default() }.says();
            assert!((5..10).all(|n| said.contains(&format!("{BESIDE}1-{n}"))) && said.contains("2.rs (") && said.ends_with(" and 2 more."), "{said}");
        }
    }

    #[test]
    fn what_leads_to_another_file_by_now_is_no_way_to_that_one() {
        let elsewhere = tempfile::tempdir().unwrap();
        let other = elsewhere.path().canonicalize().unwrap().join("other.rs");
        fs::write(&other, "none\n").unwrap();
        let mut bench = Bench::new(&[("a.rs", "foo\n"), ("b.rs", "foo\n")], &["b.rs"]);
        // unsaved, with the very text that was found
        bench.desk.texts.insert(40, Text::new(other.to_str().unwrap(), "none\n", Some("foo\n")));
        bench.desk.tell_docs();
        let (plan, _) = bench.search("bar");
        for name in ["a.rs", "b.rs"] {
            fs::remove_file(bench.root.join(name)).unwrap();
            std::os::unix::fs::symlink(&other, bench.root.join(name)).unwrap();
        }
        let (told, commands) = bench.ask(json!({"plan": plan, "out": []}));
        assert_eq!((told["files"].clone(), told["left"].as_array().unwrap().len()), (json!(0), 2));
        assert_eq!((sent(&commands, "doc_edit").len(), bench.desk.texts[&40].text.to_string(), fs::read_to_string(&other).unwrap()), (0, "foo\n".into(), "none\n".into()));
    }

    #[test]
    fn what_the_core_does_not_save_for_us_is_not_left_unsaved_where_nobody_sees_it() {
        // (the core saves no settings that cannot be read)
        const LEFT: &str = "Nothing was replaced. Left as it is: settings.json (not saved: invalid JSON";
        // the text at first; another's tab that shows it; what another writes at its end while ours is refused,
        // and whether that is heard of here before ours is taken back
        type Row = (&'static str, Vec<u64>, Option<(&'static str, bool)>, String, Option<&'static str>);
        let rows: [Row; 5] = [
            (r#"["foo"]"#, vec![], None, format!("{LEFT})."), None),
            ("[foo", vec![], None, format!("{LEFT}; it stays open with unsaved text)."), Some("[foo")),
            (r#"["foo"]"#, vec![], Some((" ", false)), format!("{LEFT}; it stays open with unsaved text)."), Some(r#"["foo"] "#)),
            (r#"["foo"]"#, vec![], Some((" typed", true)), "Replaced 1 place in 1 file. Changed but not saved: settings.json (not saved: invalid JSON).".into(), Some(r#"["""] typed"#)),
            (r#"["foo"]"#, vec![77], None, "Replaced 1 place in 1 file. Changed but not saved: settings.json (not saved: invalid JSON).".into(), Some(r#"["""]"#)),
        ];
        for (disk, elsewhere, typed, said, text) in rows {
            let mut bench = Bench::new(&[("settings.json", disk)], &[]);
            let path = bench.path("settings.json");
            let mut own = Text::new(&path, disk, None);
            (own.elsewhere, own.typed_when_refused) = (elsewhere, typed);
            bench.desk.texts.insert(40, own);
            bench.desk.tell_docs();
            let (plan, _) = bench.search("\"");
            let (_, commands) = bench.ask(json!({"plan": plan, "out": []}));
            assert_eq!((bench.said(), bench.disk("settings.json")), (said, disk.into()));
            assert!(sent(&commands, "doc_close").iter().all(|close| close["discard"] != true));
            assert_eq!(bench.desk.texts.get(&40).map(|one| one.text.to_string()).as_deref(), text);
        }
    }

    #[test]
    fn nothing_is_written_while_nobody_can_say_what_is_open() {
        let mut bench = Bench::new(&[("a.rs", "foo\n")], &[]);
        let (plan, _) = bench.search("bar");
        bench.desk.with(|s, _, cx| s.on_link_lost(cx));
        let (told, _) = bench.ask(json!({"plan": plan, "out": []}));
        assert_eq!((told["left"].clone(), bench.disk("a.rs")), (json!([["a.rs", NO_ANSWER]]), "foo\n".into()));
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
    fn nothing_is_changed_after_it_was_stopped_or_its_time_is_up() {
        for (open, stops) in [(&["a.rs"][..], true), (&[], true), (&["a.rs", "b.rs"], false)] {
            let mut stopped = false;
            for step in 0.. {
                let mut bench = Bench::new(&[("a.rs", "foo\n"), ("b.rs", "foo\n")][..open.len().max(1)], open);
                let (plan, _) = bench.search("bar");
                let (tell, _told) = async_channel::unbounded();
                let (surfaces, ended, turns) = (bench.desk.surfaces.clone(), bench.ended.clone(), TURNS.get());
                bench.desk.cx.update(|cx| bench.replace.ask(json!({ "plan": plan }), tell.clone(), surfaces.clone(), move |outcome, _| *ended.borrow_mut() = Some(outcome.says()), cx));
                let on = (0..step).all(|_| bench.desk.cx.background_executor().tick());
                let path = bench.path("a.rs");
                let text = |bench: &mut Bench| {
                    let surfaces = &bench.desk.surfaces;
                    let shown = bench.desk.cx.update(|cx| surfaces.read(cx).docs().read(cx).get(&path, cx).map(|doc| doc.read(cx).sync().text().to_string()));
                    shown.unwrap_or_else(|| bench.disk("a.rs"))
                };
                let before = text(&mut bench);
                // (one more step is not always further on: what else goes on in the background has steps too)
                let ends = stops || TURNS.get() > turns;
                if stops {
                    bench.desk.cx.update(|cx| bench.replace.ask(json!({"stop": true}), tell, surfaces, |_, _| {}, cx));
                } else {
                    bench.desk.cx.jump_clock(ANSWERS);
                }
                bench.desk.cx.run_until_parked();
                let kept = text(&mut bench) == before;
                assert!(kept || !ends, "{open:?}, {stops}, after {step} steps");
                stopped |= kept && before == "foo\n";
                if kept && open.len() > 1 {
                    let next = bench.path("b.rs");
                    let next = bench.desk.with(|s, _, cx| s.docs().read(cx).get(&next, cx).map(|doc| doc.read(cx).sync().text().to_string()));
                    assert_eq!(next.as_deref(), Some("foo\n"), "nor the next one, after {step} steps");
                }
                if !on || before == "bar\n" {
                    break;
                }
            }
            assert!(stopped);
        }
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
        bench.desk.cx.run_until_parked();
        assert_eq!(told.try_recv().map(|said| serde_json::from_str::<Value>(&said).unwrap()), Ok(json!({"done": 4, "of": AT_ONCE + 4})));
        assert_eq!(bench.said(), format!("Replaced 4 places in 4 files. It was stopped: {AT_ONCE} files not reached. Changed but not saved: 03.rs ({STOPPED})."), "it does not wait for the core");
        bench.desk.serve();
        assert_eq!((bench.disk("03.rs"), bench.disk("04.rs"), bench.disk("19.rs"), bench.beside()), ("bar\n".into(), "foo\n".into(), "foo\n".into(), 0));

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
