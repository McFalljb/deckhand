# The engine of the new core

How `deckhand-core` works, and what a lane writes to add a domain (plan [§3.1–3.3](rust-core-rewrite.md#31-two-workspaces)). The code here is shortened from code that runs. Its proofs go from the bytes of a message to those of the answer: `engine/proofs/`.

It is several packages. `deckhand-engine` has the engine, the model, the views and the limits, and names no domain. `settings`, `policy`, `terminal`, `launch`, `workspace`, `ledger`, `docs`, `activity`, `memory` and `harness` are packages of their own on top of it, `deckhand-core` has the other domains, and passes all of it on under the same paths (`crate::policy` is `policy` wherever it stands).

## 1. Adding a domain
What a lane does, in ten lines:

1. **Your folder**, your line in `domains!`, your views in `views!` and your commands in `commands!` are there already, as stubs (`tables.rs`). An ordinary domain is two files: `<domain>/mod.rs`, and `stored/<table>.jsonl` in `deckhand-core/src` for each table that is stored. Only whoever has something in a tab adds a line elsewhere: to `IN_TABS` in `tables.rs` (section 3).
2. **State:** a table for each kind of thing, in `state!`. `Kept` is stored, `Live` ends with the core. `Loose` is for what can't be copied, like a terminal's screen: only what the world did changes it, never a request. `Far` is stored and never in memory, for what can have millions of rows: they are read one by one with `cx.read(&cx.model[It].rows, &key)`, at most some hundred in a unit, whose time that takes. What nobody can read is refused, and never taken for *nothing there*. How many there are stands in a `Kept` row beside it. If all of it fits into memory, take `Kept`.
3. **A row is small, or shares what is big** (an `Arc`), and what is stored only grows. `stored/<table>.jsonl` has an example of each kind of row, its key and the row as they are in the store: `["ntc_1",{"kind":"finished","title":"Done","session":"ses_1","at":0,"read":false}]`. A line there never changes; a new field gets a new line. (That holds from the first released v2 on: before it no Deckhand of a user's has written such a store.)
4. **A command:** take its name out of `stubs!` and write `Handle<YourState>`: `about` (what it is about, so that the policy can decide), `warns` (what would be lost, by its value), `run`. All of it is asked again before every later step.
5. **`run` changes the model and answers.** It may refuse anywhere: the engine takes back what it did. What the user is told, but for `Refusal`s, is `Words` as soon as a path can be in it.
6. **What takes time or leaves this core,** a save too: `return cx.wait(on::…, step)`. A `Step` holds ids and what the user decided, never a copy of the model, and looks at everything anew. Say in `Work::EFFECT` whether it `Looks`, `Writes` (twice harms nobody) or `Acts`. What your job made is there even if your step never hears of it (its thing went, the core was killed): find it again by its id or its place.
7. **What nobody asked for:** `cx.begin(on::…, step)`, from `hear` or `due`. Its step is `Unasked`: `still` says whether it is wanted when it gets its place. For what somebody takes back, that has to be no. An error that comes to a step can mean two things, for one with `cx.wait` as well: `cx.never_left()` says that the engine never let the work leave, so nobody has done any of it. Else nobody knows how far it came. When you want to be woken, `next` says so, worked out from the state.
8. **Others:** call the domains on your line, and only those (a check looks: section 3); tell the ones above with `cx.tell(News::…)`; hear in `hear` what `news.of::<docs::News>()` finds, which refuses nothing, since it has happened. What you have in a tab says so through `sessions::InTabs`.
9. **A view** is a function of `See`. A path is a `Place`, and only `See` turns one into something that can be sent. Where others make the view and you know a part of it, you have an `in_<view>` that fills in yours.
10. **Tests:** `engine::testing::Desk` is a core in memory with clients, workers, a clock, a disk that fails and a power cut. It looks by itself that nothing acts without a record, and that nobody elsewhere is told a folder. **Those of a domain with a package of its own** build only that and what stands below it: `cargo nextest run --locked -p deckhand-policy --lib`. Its `src/engine.rs` names the domains that such a core has, `cast!(Settings, Policy)`, and each brings its own (below). Who isn't in it shows nobody and allows nothing (`Above::NOBODY`). What needs somebody above is proved in `deckhand-core`: `cargo nextest run --locked -p deckhand-core --lib`. (Without `--lib` the core is built twice.)

**What a package of its own writes,** beside its `Cargo.toml`, a link to deckhand-core's `clippy.toml`, and a line `pub use … as …` in deckhand-core's `lib.rs`, from which the scripts know it:

```rust
impl Domain for Policy {                                                  // once, and nobody above writes any of it again
    const FOR_ENGINE: ForEngine = ForEngine::Rights(FOR_ENGINE);          // if the engine asks it something
    commands! { PolicySet StandingApprovalAdd StandingApprovalRevoke }    // all of its line in tables.rs, stubs too
    fn view(view: ViewName, see: &See<'_>, into: &mut Views) { … }        // makes its views, and fills in what it knows of others' (and `names_agents`)
}
static CAST: Cast = Cast { is_on, at_the_end: check_all, ..cast!(Settings, Policy) };    // src/engine.rs: those it uses, the lowest first, and itself
deckhand_engine::desk!(CAST);
```

- **Its limits** are in its `src/limits.rs`: `pub use deckhand_engine::limits::*;`, and its own in `deckhand_engine::limits! { … }`.
- **The program goes by `tables.rs` all the same,** where the compiler looks that each command and view has somebody. So a new command stands in both: missing in the package, its own tests are told *This Deckhand has no … yet*.
- **`stored/` stays in `deckhand-core`,** for every table of every domain, and so does the test that reads it. The package's own tests don't tell you that an example is missing.

**Simple: the bell** (`activity/notices.rs`, and whose an entry is in `toolset/notices.rs`):
```rust
state! { pub struct Activity { notices: Kept<NoticeId, Notice> = "notices" } }

pub fn bell(see: &See<'_>) -> NotificationsView {
    let rows: Vec<_> = activity::bell(see).filter(shows(*see, None, Reach::OwnSession)).collect();
    NotificationsView { unread: …, rows }
}
impl Handle<Toolset> for NoticeClear {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let which = meant(cx, |_| true);
        activity::clear(cx, |id| which.contains(&id));
        Ok(Done {}.into())
    }
}
```
**Hard: closing a tab** with unsaved text, unsent comments and a running program (`sessions/close.rs`):
```rust
impl Handle<Sessions> for TabClose {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> { /* the tab, how far away it is, whether anything is lost */ }
    /// The program that ends, and what the domains above have in the tab. The user agrees to each by its value.
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> { lost(self, cx).ok()? }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let closing = Closing { tab: self.tab, closes: closes(&self, cx), unsaved: self.unsaved.unwrap_or_default() };
        if !cx.model[Docs].is_shown_in(self.tab) { return closing.go(cx); }
        // The window sends what was typed and isn't here yet, and then answers.
        cx.wait(on::window(self.tab, DocState { … }), closing)
    }
}
impl Step for Closing { type Came = DocStateReply;          … { came?;  self.go(cx) } }
impl Step for Saved   { type Came = Result<(), Refusal>;    … { came??; self.0.go(cx) } }
impl Step for Stopped { type Came = Exit;                   … { came?;  self.0.go(cx) } }

impl Closing {
    /// As far as it gets now. It looks at everything anew, so what was typed while the program ended isn't lost.
    fn go(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        lost_above(cx, &self.closes)?;                                                 // a comment that came meanwhile
        if let Some(doc) = cx.model[Docs].lost_with(self.tab)
            && docs::decided(cx, doc, &self.unsaved)? == UnsavedFate::Save            // only the revision that the user saw
        {
            docs::save(cx, doc)?;                                                      // only over what the text began from
            return cx.wait(on::word(docs::SAVE_WAIT), Saved(self, doc));
        }
        let child = cx.model[Sessions].tab(self.tab)?.child();
        if let Some(child) = child.filter(|child| cx.model[Terminals].running(*child).is_some()) {
            terminal::stop(cx, child);
            return cx.wait(on::word(STOP_WAIT), Stopped(self));
        }
        IN_TABS.iter().for_each(|it| it.let_go(cx, &self.closes));
        docs::let_go(cx, self.tab);
        cx.model[Sessions].tabs.remove(&self.tab);
        cx.tell(News::TabClosed(self.tab));
        Ok(Done {}.into())
    }
}
// in `hear`, when the terminal says that the program ended: everybody who waited for it goes on
cx.end(exit, |step: &Stopped| step.0.tab == tab);
```
**If a wait of yours stands in the model, too** (who waits, a question that is shown), its step takes that away in `given_up`, not in `go_on`. A refusal undoes its unit, and whoever takes a request back never gets there. `given_up` comes after every end that is a refusal, in a unit of its own, and says why (`activity/{wait,asks}.rs`): `Unheard` if whoever asked is gone and hears nothing any more, else `Refused`, which is also a cancel, whichever link says it. It has the refusal, too, as whoever asked is told it.

**If what a wait is for goes away,** like a tab whose program is still looked for: `cx.end_with(&why, which)`. Every such wait ends with that refusal at once, also one for work that only looks. What acts is told to stop, and what became of it counts.

**If somebody notices something of what waits,** like a question that the user is shown, say `cx.is_noticed()` in that unit. Then it was done, and is stored as running, though nothing that lasts has changed. **And if somebody's answer ends it,** use `cx.answers(&reply, which)`, not `cx.end`: the request is over in that very unit, and the store has the answer. After `end` a step goes on in a later unit, and a crash between the two loses what somebody has said.

**Slow, and by itself:** a worker's task, and what is due.
```rust
#[derive(Debug, PartialEq)]                                      // the same twice in the queue is one
struct ReadNote(Place);
impl Work for ReadNote {
    type Made = Vec<u8>;                                         // what the step is given
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);           // once it has its place
    fn work(self, outside: &mut dyn Outside) -> Result<Vec<u8>, Refusal> { Ok(outside.files().read(&self.0, 1 << 20, Over::Refuse)?.bytes) }
}
impl Domain for Jobs {
    /// The first time that something is due, also if that is past. `Moment` only ever goes on: an hour of the day is worked
    /// out from `now.wall`.
    fn next(model: &Model, now: Now) -> Option<Moment> { model[Jobs].rows.iter().filter_map(|(_, job)| job.due(now)).min() }
    /// Does what is due by `cx.now()`, in a unit of its own. Afterwards `next` says something later, or it is called again
    /// only in 5 s.
    fn due(cx: &mut Cx<'_>) { … cx.begin(on::work(ReadNote(place)), Began(job)) … }
}
```
`Outside` is all that a worker has of the world. What it lacks for you, you add there, so that the made-up world can be it.

**Files and folders** are `outside.files()`: thirteen acts, each a thing that somebody wants done (`engine/io/files.rs` has the table). You look, decide, and name what you mean:
```rust
let files = outside.files();
let Found { real, is: Some(is) } = files.at(&self.what, Last::Itself)? else { return Err(…) };
let to = files.at(&self.into, Last::Followed)?.real.inside(real.name()).expect("a name");
let (made, folders) = folders_above(files, &to);                 // which it made, also if it broke off
Ok(folders.and_then(|()| files.move_to(&Item { at: real, is }, &to)))  // `NotDone { why, left }`: see below
```
(compiled and tested as `PutAway`, `engine/proofs/disk/single.rs`.) An act never replaces what you didn't name, and refuses if it isn't that very thing any more (`Changed`). Keep `Item`, not a path, for whatever is done later. A list says of each folder whether all of it is there: only then does a name that is missing mean that nothing has it. Who may, what is asked and what goes into the Trash instead is yours.
- `save` is the one act that follows a folder which has become a link. Whoever saves after a look says in `Save::within` which folder that was (`files.at` of it): then it lands in no other.
- `remove` and `copy` take the whole list, `files.list(&at, &reach)?`, or `Listed::only(item)` for a file: exactly that goes, or is copied. What isn't to be in a copy you take out of its `entries`. One that isn't whole is refused (`Unlisted`), and so is anything deeper than 256 folders. `remove` is only for what Deckhand made itself.
- `Trashed`, `Item` and `Listed` can be stored, so undo can be another core's.
- **`NotDone { why, left: None }`: all is as it was, or where others have put it.** Say `why`. After `Changed` or `Missing`, look again (`at`, `list`) and let the user decide again. Never repeat it by yourself with the new item: that is another thing than the one they meant.
- **`left: Some(place)`: something is there now that wasn't, and nobody puts it back.** An act undoes nothing, since it can't tell what others did right before it from what they did right after it. (Only `remove` does, as long as nothing has gone.) What it is, `at` says:
  - the thing you named, by its `id`: it was done, but in a folder that somebody had just moved. Keep the new item, and say where it is;
  - something else: somebody put it in the place of yours in the last moment, and it went in its stead. It is theirs. Say where it is, and touch it no more. In the Trash it has its note, so the user can put it back;
  - `….removing-…`: what you were removing, or the rest of it, with whatever came into it. List it and remove it again only if all that is on the new list was on yours;
  - `.tmp-…`: half of what you were making. Something of somebody else's is in it, or the disk is broken. Say so.
- **If the core is killed in the middle of an act** nobody hears an answer. What was there before is where it was, where it was to go, or beside that as `Notes.md.removing-…`, which everybody sees. What the act was making is one `.tmp-…` beside its place, which nobody is shown (`tree::is_unfinished`), and never something that looks whole. No act clears these by their name alone. A domain that has written down what it began (a copy: into which folder) can say after a core's end that one is there, and offer to take it away. A save leaves `.Notes.md.deckhand-….tmp`, which can be the only copy of what another program wrote: `save::left_beside(path)` finds them, and whoever restores a document shows them.
In a test, `desk.there.0.borrow().files` is a made-up disk: `put`, `link`, `mode`, `mount`, `has_room`, `ignores_case`, and `tree` to compare. `disk.meanwhile(n, …)` has somebody else act right before the change number `n` of the next act, and `disk.at_call(n, …)` before any call to the disk; `disk.steps().stops(n)` cancels the job there, and `dies(n)` kills the core. `disk.fails(n, times)` breaks the disk after `n` calls. Without a `Desk`: `work.work(&mut a_worker(disk.files()))`, and in a temporary folder on the system's own disk `a_worker(disk::real(home, &steps))`.

**Who gets at a file or a folder** is said by `workspace` alone, for each kind of act (`For`: list, read, write, journal, change, reveal, take in), and it is asked twice:
```rust
fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> { workspace::reach(cx.model, cx.caller, &place, For::Change).map(|it| Target::new(it.at, …)) }
let bounds = workspace::bounds(cx.model, cx.caller, &place, For::Change)?;     // in `run`: it goes with the work
let Found { real, is } = self.bounds.look(outside.files())?;                   // in `work`: where that path really leads
```
What was opened by its path since then is judged once more: `bounds.judge(files, &found)`. What stays open, others ask for by `reach_opened`. In a test a folder is a project by `cx.model[Workspace].allow(folder, others, readonly)`.
- `Reached::at` is how far it is for the policy, and `readonly` that nobody changes it here. A file like `.env` can be listed by everybody and read by the user at this machine; its text goes into no journal. The user's own prompt in a harness's folder does: whoever keeps a file open keeps `Opened { real, sign_in }`, which says so.
- **Another checkout of a project's repository** is listed by everybody but a tab's agent. A document in it is opened, edited and saved by the user here and in a browser. Files makes, moves and removes nothing in it (`For::Change`), until a tree shows it in the place of the project.
- **`workspace` is told what it can't know,** in the unit in which it changes: `works_in` (a session's folder), `uses` (pinned, work waits), `seen` (a conversation was heard of), `holds` (folders that are Deckhand's or an account's, and what Settings may do in them), `changed` (something changed on the disk). What stands above it and has something to say of its folders is a `workspace::Above` in `ABOVE_FOLDERS` (`tables.rs`).
- **Whoever reads all conversations** is an `Above` whose `reads_again(cx, reading)` says `true`. It tells `seen_all(cx, reading, found, whole)` in the end, **also if it couldn't:** that `Err` is what whoever asked for the scan hears. `reading` says when it began, so a slow one can't bring back what a later one no longer saw. Conversations are kept by the folder as it is named there, and after every look `workspace` works out from these names which projects there are. While one of them can't be looked at, no project goes.
- **What git says of a checkout** is of that very one: `one_checkout(model, folder)` before it runs, `git_says(cx, &one, …)` after it. It goes along when the checkout is moved, and if another one has its place by then, it is of nobody.
- **Whatever couldn't be looked at is unknown, and not gone.** Only what is gone is taken off a list. Of what is unknown the last that was known stays, the reply says so in `problem`, and nobody gets anywhere by it.

**Git** is `outside.git(&git, within)`: questions to the user's own git, with the few options that each may have, and all of them in that time (`engine/io/git.rs` has the table). `launch::git(cx)?` gives the `git` when the job is made.
```rust
let git = outside.git(&self.git, MAKING);
let Some(Found { repository, .. }) = git.find(&self.of)?.filter(|found| !found.is_redirected) else { return Err(…) };
let folder = outside.files().make(&self.at, &New::Folder(…)).map_err(|not| not_made(self.at.name(), &not))?;   // its own, where nothing was. Git takes an empty one
let branch = git.change(&repository, &Ask::new(Change::Branch, ["--", &self.branch, &commit]))?;   // `is_done()`: then this one is its own, too, at that commit
let ended = git.change(&repository, &Ask::new(Change::WorktreeAdd, …))?.ran.end;                   // from here on what is in the folder can be its own
Ok(Made { mine: Mine { of: repository, folder, branch, has_checkout }, ended })                    // and once there is a folder, an error of git's is told with it
// in the step that hears of it
if ended != Ok(End::Code(0)) { cx.begin(on::work(TakeBack { git: launch::git(cx)?, mine, nonce: cx.nonce() }), IsTakenBack)?; }
```
(compiled and tested as `MakeCheckout` and `TakeBack`, `engine/proofs/git.rs`: **copy that one.**) Keep the `Repository`, not the folder: `find` is for a folder that the user trusts. An answer whose `code` is `None` was cut.
- **`Err`: nothing was done. `Ok`: it began,** and `ran.end` says how it ended. After anything but `Code(0)` a part can be done, or all of it: look again. `left` is a lock that is there now. A commit says by itself whether there is one, also if a hook after it failed. `Head::Unknown`: there may be one, so never say that there is none.
- **Take back only what this very attempt made, each thing by its own proof:** that a folder is yours (`Item`, `Cloned::is`) says nothing of the checkout in it, nor of the branch, which is yours at the commit that you gave it. Without a checkout of yours only the empty folder goes. With one: `Change::WorktreeMove` to a name that nobody knows (`cx.nonce()`), look at it there, and then `WorktreeRemove` without `--force`, or back again. Looked at under its own name, it can get a file that git ignores right after the look, and lose it. What isn't as you made it, or can't be told, stays, and you say where. That is a job of its own, begun in the step that hears of the failure, since in a job that was cancelled or is out of time nothing begins any more.
- **After a core's end nobody cleans up.** Whoever makes something for a while (a dock, the copy for a skill's checks) stores where before the job begins, and clears it at the next start.
- **A clone** gives two answers: `is` says that the folder is yours, `is_done()` that all of the clone is there. **At a commit** it is `CloneAs { at: Some(commit), .. }`: no branch, and that commit, though the other repository goes on meanwhile.
- **A program that changes something and then ends** (a skill's check, a dock's recipe): `outside.run(&run)`, from `launch::run(cx, ToRun { … })?`. What it started ends with it, but for what has left its process group: a daemon goes on, and nobody here knows of it. What it said last can have a secret in it.
- **In a test** the answers are yours: `desk.there.0.borrow().answers.to("/w/r: status -z", || answer("…"))` (a word with a space in it is in quotes); or the real ones, in a temporary folder: `a_real_worker(home, &steps)` with `users_git(home, path, &[])`.

**What needs a core with nobody there** each domain says of itself: `fn keeps_awake(&self, now: Now) -> bool`, asked after every turn. It is false unless you write it. The engine counts whoever is connected, requests that aren't over and what isn't stored yet, `launch` every program that somebody wants, and `docs` text that isn't in its file yet (until W3-A's journal has it). So a run, a service or a plugin's command that is a program needs no word more. These have to answer for the rest: *W3-B* a held session that is no program of `launch`'s; *W4-F* (jobs) an enabled schedule, and a run that waits; *W4-F* (services) one that is due, waits to start again, or is away; *W4-I* (plugins) a plugin with `background = true`, and a command that waits in its queue; *W4-G* (machines) a linked machine that is online and has something running there; *W3-E* (web) that web access is on. A plugin's host that only idles keeps nobody.

**What is kept for one viewer** goes by their client, not by their link or their device: two pages of one browser look at different things. `See::client` and `cx.client()` say which one it is. Whoever keeps something for one says so with `fn keeps_for(&self, client: ClientId) -> bool`. Then the engine waits for that client for an hour after its link is gone, and tells `links::News::Left(client)` when it isn't waited for any more: let go of it there. Without a word nothing is waited for.

**How a core ends** is told apart in `engine/ends.rs`. For `quit` and *stop all* (*W4-H*) a handler calls `ends::quit(cx, &unsaved)` or `ends::stop_all(cx, &unsaved)` last: after the window has sent what was typed, what is to be saved is saved, and the services have ended. **From the commit that says so, a core takes nothing more:** no message, no new link, and nothing that is due. Whoever hears nothing asks the next core, which says that it never ran. What has happened by then still counts, and is told to whoever waits for it: a save that was on its way, a job's end, what the session holder says.

**A program that goes on without the job** (`launch`) is the session holder's child: a shell, an agent, a job and its script, a service, a program of a plugin's.
```rust
let plan = LaunchPlan {
    spec: Spec { program, args, folder, env: Env { is_for: For::User, sets } },  // or `For::Nobody`: a short list, and what was approved
    role: Role::Terminal(size),
    placement: Placement::Host,
    speaks: Some(Speaks { speaker: Speaker::Agent(agent), tab, session }),       // it gets a token of its own
};
let child = launch::start(cx, Owner::Tab(tab), plan)?;                           // or it is refused, and nothing was begun
…child = Some(child);                                                            // its key goes into your row, in the same unit
cx.wait(on::word(launch::WAIT), Started(tab))                                    // if somebody waits to hear how it went

// in `hear`. The first and the last are said again after each new link to the holder
launch::News::Runs { child, owner, program } => …
launch::News::Failed { child, owner, why } => …                                  // it never ran, and nothing of it is left
launch::News::Over { child, owner, exit } => …                                   // write down how it ended, then `let_go`. `None`: nobody knows how, or whether it ever ran

launch::let_go(cx, child);                                                       // in the very unit in which its owner goes. It ends what still runs
cx.wait(on::work(launch::look(cx, spec)?), step)                                 // a program that only looks (`claude --version`) is a worker's
```
- **A start is never sent twice.** Its record is on the drive before the holder hears of it, and the holder's next list says what became of it. So whoever has waited in vain lets go of the child before starting another. *It isn't on the list* means that it never ran only if the store lacks nothing: after a power cut, or with a store that was put back, such a start is over, and nobody knows how.
- **News of a child that you don't know is nothing to you.** One list can bring news of two programs, and with the first you may let go of the second.
- **`let_go` is enough, whatever becomes of the holder.** What a dead one left running is ended by a worker (`launch/to_end.rs`), if it is still that very process, and stays written down until `Outside::end` says that it is surely gone. Not a service: it is found again by its lock (W4-F). One of which its holder never said which process it is stays written down, too, but nobody can end it: nothing is ever ended by a guess. It is gone when that holder says so, after the time that it needs to end one, or when the machine is started anew: after that a process number is somebody else's. What a holder has and no start names, since an older store was put back, is let go of and written down in the same way.
- **`launch::may_run(model, child)` says whether there can still be a program of a start,** also after `let_go`: `Yes`, `No`, or `NobodyKnows`, if its holder went without saying what became of it, or what is written down of it can't be read. What only one program may write to, like a conversation, is free at `No`. The user can go on without knowing, by `harness`. **`News::Gone(child)` says that it is `No` from now on,** once, however that came. Whoever keeps something for as long as a program may run lets go of it there.
- **`launch::end(cx, child)` ends a program, and its owner keeps the record and the screen.** `Over` follows, and `Gone` with it (unless its holder died meanwhile).
- **What a program without a terminal leaves in its process group ends with it** (the holder does that). Whoever is to go on leads a group of its own.
- **`start` never waits.** It refuses if the holder is away or full. In the unit of something that has happened it refuses, too, since that can't be undone if the drive doesn't take the record: whoever wants a program by itself starts it in `due`, or in a step.
- **What an agent may, `policy` says,** each time that somebody asks: before it starts, and at each of its commands. So whoever starts a new one calls `policy::begins` before `start`, in the same unit, and nothing when it ends. Its token only says who it is. It is good as long as its very program is there, and the system is asked that at each command, also of one that waited.
- **Who still has something to put in.** *W2-E:* all else that the holder is told (`cx.tell_holder` with `terminal::Sole`). *W3-C:* `launch::users_environment`, before anything can start. *W3-B:* a new tab goes with `Failed`; one that is started again keeps its old child (section 3).

**What isn't about the domain:** 5 lines for a domain with a view, 4 for each command, 7 for each wait. What can be forgotten doesn't build: a command without a handler, one that is about something and has no `about` (`cargo build` and the tests say so, `cargo check` doesn't), a reply of another type, `pending` without a wait.

| `on::` | What comes | How long at most |
|---|---|---|
| `work(work)` | what a worker made | `Work` names its pool, its effect and its time; before that, 60 s for a place |
| `window(tab, command)` | the window's answer | the command's own time (`timeout_ms`), a minute for a page or an app, three for a person; and 10 s |
| `call(link, what)` | *done* | 10 s |
| `command(command)` | the reply of another command | as long as that takes. Section 3 |
| `word(at_most)` | whatever `cx.end` is given | what you say |

## 2. A turn
An event goes in: a link opened, said something, closed or has room again; a job is done; it is time. It is done in one or several **units.** A unit is all or nothing:

> read → *known already?* (its stored answer is said again) → `about`, and the policy decides → `warns` → a question to the user if either wants one → `run` → the domains above hear the news → **one commit** → views → messages → events → what goes to others → the answer

- **The tables remember what a unit changed.** That one record saves it, undoes it, says that it did something, and says which views to build again.
- **What leaves, leaves after the commit.** `Cx` collects it.

| `Effect` | For example | Before it leaves |
|---|---|---|
| `Looks` | a `git status`, a question to the window | nothing |
| `Writes`: twice harms nobody | a file is saved, with a flush of its own | the request is stored as `running` |
| `Acts`: never twice | a click in a page, a prompt, a program | the same, and the drive has every commit so far |

- **A request has one record,** whoever does its parts. A part (`on::command`) that changes or does something writes `running` under the request's own id, and only the request itself ends it.
- **Everything is looked at again before it goes on:** `about`, the policy and `warns`, before each step after a wait and before anything leaves, and for a part also those of its whole. What is gone or isn't allowed any more is refused. An open question goes with its thing, and with the rights of whoever asked: a token that is taken back ends its questions and what it has in the queue.
- **A yes is to what the user read: the target, the words of `asks`, and each loss, by value.** Something else to lose is a new question. If less would be lost by now, the yes still holds. The target alone is only how far something is and of which kind, so **`asks` names by its own id whatever a request names by another name** (the agent of a tab: which one that is now), and nothing that changes without being something else: no title, count or time, nor what the command itself changes on its way. With other words it is asked again, and what has begun is `stale`. (A command for another machine is only known by its name here: there it is asked again.) Who asks for the same thing again takes the first one's place in the question, and the first ends as `cancelled`.
- **A request that isn't over is in one place** (`life.rs`): it is the next to be done, or it asks the user, or it waits. Each wait has one end, and what comes later finds nothing to end. A link that closes ends what was asked of it. A program that hangs up, like a command line that was killed, ends what it only waited for: a page, or a word. Its jobs go on, and so does its question to the user, whose yes still does the command. A job that isn't wanted any more is cancelled, and keeps its place until it has really ended.
- **A cancel counts from the unit that accepts it.** Nothing new begins, and what only looked gives its step the cancel instead of what it saw. What acts has 5 s to say what became of it, and that is its true result; then nobody knows.
- **Too late, and it may have been done, is `interrupted`** and `unknown`, never `timeout`. What came in time is never called late. Whoever hears `disk_full` or `not_found` takes it that nothing was done, and sends it again. So once something of a request was stored, or has left and acts, in whichever of its steps, no reason that the engine itself has against the rest is told like that: the disk is full, the tab is gone, there was no time, no place or no window. That is `interrupted` too, with the reason in its words. What a request began beside itself with `cx.begin`, and that does more than look, counts from the unit that began it, also if it is taken back before it has started (`docs::discard`). In that rare case `interrupted` is too careful, and its words say why the rest wasn't done; that is better than a second record of who still wants what. **What a step says in its own words, or passes on from whoever did the work, is told as it is.** So a step that refuses after an earlier one did something says itself what is done, or undoes it.
- **A turn does at most 1,000 units.** The next one goes on at once with the rest, after whatever else has happened. So work that begins itself again and again costs nobody else their turn.
- **A mistake (a panic)** costs the one command if nothing was changed yet. Otherwise the core ends, and the next one goes on from the last commit.

## 3. Domains and each other
The list, and the four rules for two that seem to need each other, are in plan §3.1. Down goes a call, up goes news: a domain says what happened and doesn't know who listens. Those that have it on their line hear it in the same unit, after the handler, in the list's order. Some places need a word:

- **A command that names a tab or a session** stands in `sessions` or above it.
- **News that comes from above lifts no command.** They are kept below, and whoever is above puts theirs there: `wait` gives out what `activity` has for an agent, and `mail` adds its messages to that.
- **What a lower domain has to know, it is told beforehand.** `doc.open` and `doc.state` can name a tab, and stand in `docs`, below `sessions`. So whoever makes a tab that shows a file, `viewer` for a new one and `sessions` for one that comes back after a restart, tells `docs` in the same unit which file it is, long before anybody opens it. `docs` keeps that by the tab, until `docs::let_go`.
- **What closes asks upwards.** Something in a tab can belong to a domain above `sessions`: unsent comments, a job's run, a half filled form. `sessions::InTabs` has two functions: what would be lost, or why it can't be done as the user decided; and doing it, in the very unit in which the tab goes. `Closes` says which tabs, whether a whole session goes with them, and after which unit the user's command came: `cx.unit()`, kept in a row when it is made or changed, says whether they can have known of it (`#[serde(skip)]` in a stored one: no question outlives the core). `IN_TABS` in `tables.rs` names who has such things; `comments` shows the way. An unsent comment is spoken of first, an unsaved text after it, each with a code of its own.
- **Whoever replaces a program has two for a while.** The new one's key stands beside the old one's, and takes its place only in the unit that hears `Runs` of it. There, and nowhere earlier, the old one is let go of. With `Failed`, and with an `Over` before any `Runs`, only the new one goes. The old one stays as it was, with its screen and how it ended. `probe` shows the way. **Of an agent only the row and the screen stay until the new one runs, and its program doesn't:** two of them would write into one conversation. So all that can be known of the new one is asked first and the old one is ended with that (`harness::restarts`), and the new one starts once `launch::may_run` says no of it. If that fails nevertheless, the old screen is still there and says why.
- **A view of several domains** has several names on its line in `views!`. The first makes it, and each of the others fills in what is its own. `confirmations` is one: the engine's questions, those of agents and those of plugins stand in it side by side, with ids of one kind.
- **A file of the user's is changed by `ledger::change`, and by nothing else.** So undo, kills, a full disk and *somebody changed it meanwhile* are settled there. `cx.wait(ledger::change(cx, Change { … })?, step)`: `Ok` in the unit in which it is done, and a refusal says that nothing was changed, or what is left. What you keep to:
  - One thing that the user could take back by itself is one change, and many of them are a group. At most 64 parts, at least one, and no two in one place, or one in the other: only two lines of one file. A line isn't empty, and comes without its end.
  - `was` is what `ledger::look` told a worker of yours, or what somebody was shown. If it isn't so any more, it is `stale`: look again, and never repeat it by yourself.
  - Nothing that can hold a secret (`credentials_file`), and nothing larger than an undo can look at (`too_large`). A move stays on its disk.
  - A line is known by its text, in whatever file has that path by then. A whole file goes into whatever folder has the path then, if what you said is there is there.
  - What is only in the store is `ledger::chosen`, in the unit in which it is set. The command that sets it back calls that, too.
  - Whoever hands out a text asks `ledger::is_open` for its real place (`Files::at`): it sees no link on the way, and no second name of a file.
- **A proposal is a stored command.** `proposal.approve` waits with `on::command(…)`: the engine does it as the caller's own, just as if they had sent it now, by their rights, for what it is about now, and with a question if something would be lost. So `ledger` names none of those whose changes are proposed.
- **A grant answers in one way:** as a fact in the target. Every command that a grant can cover is about `Is::LibraryItem { granted }` and stands in a domain above `ledger`. Its `about` asks `ledger` whether a grant covers this agent, this act and this item. `decide` can turn an *ask* into a yes with it, and never a *refuse*. A standing approval decides nothing: agents are told it.
- **Another machine's things.** This side's gate decides about a command that names them, by this side's rights. Only then does `machines` pass it on, and no domain here sees it. A few are done here all the same, because they are about what is shown here: selecting a project, showing a session, copying a selection, a click on a link in a terminal; or because they go from this machine to the other, like a copy of a conversation (`stays_here` in `tables.rs`). They alone may name things of two machines.

**What an agent may do** is in `policy`, and nowhere else. For whoever starts agents or asks what one may:

1. `policy::begins(cx, agent, Origin::new(by, project, confinement, shell))?` comes first, in the unit that makes the agent and before `launch::start`. It writes down where the agent's rights come from. Without it the agent may nothing.
2. `by` is `StartedBy::User { role }` for the user or Deckhand itself, `Agent { agent, place, beside, for_job, asked }` for another agent, which never gives more than it has, and `Elsewhere(AtHome::default())` for one of another machine. That says once that it is a visitor, is never refused, and gives it nothing yet.
   - **`policy::visits(cx, &agent, rights)` says what it has on its own machine now.** It never refuses, also if that comes to nothing here, so its unit is always kept, and whoever the visitor started here follows from it in the same unit. While the other machine can't be reached, its last word goes on counting for those that it started here: the user here can take that away at any time by their own settings. Whoever has the link (W4-G) calls it with each new one **before** passing anything on, and whenever something changed at home.
   - A visitor is in no project here: all of this machine is `AllLocal` from it, whatever `place` you give for somebody that it starts. While its role here reaches less, it and whoever it started may nothing, and both hear which setting would help.
3. A refusal says that whoever would start it may not start one there, and which setting would let them, if one does. Pass it on as it is: the unit is undone, and nothing is left of the agent.
4. **When its program ends, say nothing here.** Its token goes, and with that all that it could do. It can go on later, and then it is what it was: its parent's child, with the rights that follow by then. Call `begins` for one that goes on only if it does so in another project or confined otherwise. It stays whose it was, whatever you say. **But `place` is how far it is from its starter now:** if you know that, say it with an `Agent` that names the starter, whoever has it go on. If you don't, it is *the same project* where the two are in one, and else the farthest on this machine. When a starter goes to another project, `policy` sees to those that it started.
5. `policy::forgotten(cx, &agent)` when it can never go on: whoever keeps the agent's record calls it, in the unit in which that goes. As long as somebody that it started is remembered, its row stays, so that they never have more than it gave them.
6. `policy::rights_of(model, &agent)` is what it may do *now*. `None` is nothing. (`policy::stands` also has why, if somebody knows: a setting keeps its starter from getting to it, or can't be read. Only `authority` needs that.) Ask each time and keep no copy, neither in a row nor in a `Step`: the user can change it between any two of them. `policy::would(model, &agent, &origin)` is what it would have if it began or went on like that, or why `begins` would refuse it: nothing is written down. `harness` asks it before it ends a program, and keeps the next one to it.
7. **Its token holds no rights.** It is given with `Gets::Nothing`, and the gate asks `rights_of` for each command and before each step after a wait. So a change needs no push, and holds from the next turn on, also for what waits already.
8. `policy::standing(model, &project, role)` is what the user approves of, to be told to an agent when it starts and after each compaction. It is text and decides nothing.
9. `cx.model[Policy].everywhere()` has what is set for scripts, and for whoever is in no project. `policy::import(&settings)` gives the rows that a new store gets for v1's settings, before there is a core.
10. A test gives an agent its rights with `may(cx, n, level, reach)`, or with `Desk::agent(n, level)`, which gives it a token and a link too.

**Whoever wants a coding agent** says it with a `Wish`, and `harness` does the rest. The table of refusals and their order is at the head of `harness/start.rs`.

1. `harness::looks(cx, &wish)?` refuses what can be known at once, and gives the work that looks for the program and the conversation: `cx.wait(on::work(looks), step)`. In the step `harness::start(cx, &wish, &saw)?` asks everything again and does it in one unit: `policy::begins`, `activity::comes` or `again`, `launch::start`, `began`, and the row of what it was started with. You call none of these yourself. What becomes of the program, `launch` tells its owner as always.
2. **A conversation has one writer**, from that unit until its program is surely gone. Whoever else wants to go on with it hears `still_running` with the tab that has it, or `busy` while the program is still ending. Sometimes nobody can tell: a program from before may still run, an agent hasn't said yet which conversation it has, or its record is missing, older than the program or can't be read. Then the user decides, about that very program, **and agrees to nothing else:** it goes on, and whoever comes next is asked, too. Only an earlier program of the same agent is ended then, if it still runs, and the record of one that nobody has any more goes. So a command that starts an agent has `harness::warns(cx.model, &wish)` in its `Handle::warns`, puts `harness::agreed(cx.model, &wish)` into `Wish::warned` in its `run`, and keeps that with the wish. A doubt that comes up later isn't among it: `busy`, and whoever wants it asks anew. A job can ask nobody: its list is empty.
3. **One that starts again** ends first, as two would write into one conversation: `looks` as above, and in its step `restarts(cx, &wish, &saw)?`. That asks all that `start` will ask, and only then ends the old program: nobody ends one for a new one in another way. It ends only what was there at the look, in the conversation that it was in then: else `stale`, and you look again. `Some(child)`: when `launch` says `Gone` of it, look again and `start`. (A new core asks `launch::may_run`.) `None`: nothing runs, so `start` now. Its old record in `launch` stays, with the screen, until the new one runs.
4. `Begun::prompt` is what the agent couldn't be given with its start. Keep it, and give it once `harness::can(model, agent, &Do::Prompt(…))` is `Yes`. Everything else that an agent is to do goes through `harness::tell`, which refuses in the harness's own words what it can't.
5. `harness::started(model, agent)` is what the agent runs with, or ran with last. No setting of today says that, and what is only on its way isn't there yet: with one that never ran, what was before stays.
6. **An adapter** implements `harness::Harness` in its own domain and has a line in `ADAPTERS` (`tables.rs`). What is always so of its harness is data (`Facts`), and what it can't do is a value there, with the reason. In `Own` it says what its program *is* kept from, started like that, and never what it was to be kept from: the two are compared, and `not_known` holds nobody.

**What an agent does** is in `activity`, and nobody else keeps it. Its `mod.rs` has the whole door. What it takes to use it:

1. **Whoever makes an agent** calls `comes(cx, agent, New { … })` after `policy::begins`, and `began(cx, agent, child)` in the unit of `launch::start`. **Whoever has one go on** (its tab is there again, or somebody resumes it) calls `again(cx, agent, known)` in place of `comes`: it stays who it is and whose it was, and nothing of its last run counts. If the new program takes the place of one that runs, `began` waits for the unit that hears `Runs`, and that lets go of the old one. When its tab goes for good, `forgotten`: that keeps the record, so it calls `policy::forgotten` itself. That its program ended, `launch` tells `activity` without you. Only after `launch::let_go` say `ended`.
2. **Whoever speaks with a harness** says what it saw with `saw(cx, agent, child, Seen { began, conversation, facts })`, just as an integration does with `agent.report`, and gives the agent what comes back. One `Seen` is what one hook saw, or one message: **all of it counts, or nothing.** `Odd::Before` says that it is of a conversation that is over, and then there is nothing to give. `child` is the program whose words these are: those of an earlier one count for nothing. Whoever reads what a program without a terminal prints says at its end `was_read(cx, agent, child)`. Until then, or for 5 s after the program ended, or until a result is there, **nobody hears that it is over**: no view, no event, and not whoever started it. So *failed* is never followed by *done*.
3. **A result counts once its report was answered.** An integration waits for that answer, 2 s at most, before it lets its program end: a token ends with its program, and what is still on the link then is gone. A hook waits for its answer anyhow. **Over links only one speaks for an agent:** the one that said last how everything is. A report over a new link begins with `now`, and one over an older link is refused with `not_now`.
4. **What is late, repeated or of an earlier conversation** you needn't know: say everything as it comes, with `began` if a hook saw it. `Activity` in the protocol crate orders it, tells each thing once (`Came`), and knows it over a restart. Only two things an adapter has to say itself: which conversation a report is of (`conversation`, in each one; with `resumed` when that begins or goes on, also if its id stays, and again until a report with it was answered), and that a list has only what runs in the background (`Fact::Tasks`, `background`), as Claude's does when one of its subagents stops. The five rules for a harness's hooks stand at `AgentReport` in the protocol crate, and what a reader sees of what comes late in the table at the head of its `activity`.
5. **Whoever goes by what an agent does** asks `does(model, agent)`, which says since when, and asks again right before it acts. `News::Changed` says that it does something else, `Saw` what was reported, `Apart` that another conversation runs in its tab: what was for the one before is to be dropped. `Gone` is for good: an agent without a tab that ended goes as soon as whoever started it can't have it go on any more. Who started it stands at the agent alone. Its line among its starter's tasks is made from that for each reader, and `TaskRow.agent` names it there, unless they may not see it.
6. **Whoever has a command that names an agent** calls `find` and then `target` in its `about`, or `goes_on` for one that has ended. All that `authority` has to know is in there: how far it is, who started it, another account, Atlas. A hidden one and one that never was are told in the same words.
7. **Whoever tells somebody something of an agent** asks `is_shown(see, agent)` first. `activity/shown.rs` is the one place that says who sees which agent and what of it: the view, both commands and every event go by it. An event about an agent that its reader may not see isn't told to them, nor one about that agent's tab, nor its commands. Whoever did something, or asks for it, is told only if `see.knows(&caller)`. **A view that can name an agent, or a tab that one is in, has `shown` at its line in `tables.rs`.** `Shown::check` goes through every view of every reader after each turn of every test: one that names a hidden agent doesn't pass, nor one without that word that names any. A plugin gets nothing of what is said in a conversation. And what a harness or a model wrote goes through `See::all`, so nobody elsewhere is told a folder.
8. **Whoever has a question of an agent's to the user** says `asked` when it comes, and `answered` when it goes. What an agent is told when its conversation begins and after each compaction comes from whoever `ABOVE_AGENTS` in `tables.rs` names first: implement `AtItsStart`, add yourself there, and leave out whole pieces if there isn't room for all.

**What an agent is told** is in `activity` too: one queue for each agent, stored, whichever way it goes from there. What it takes to use it:

1. **Whoever has something to tell an agent** calls `tell(cx, agent, NewsItem::…, Voice::…)` in the unit in which it happened, and is done: `activity` gives it to a `wait`, a notice, a hook's answer or the next prompt, once, and again with the same number if nobody said that it was shown. `Voice::Wakes` begins a turn. `Quiet` goes along with whatever goes next, but a message that expects a reply is never quiet. A text that is too long for an answer is shortened there and names the command that has all of it, so that command has to have it. 500 pieces wait for one agent: then the oldest go, and it is told how many. What was answered and what expects an answer never goes, so whoever tells that needs a bound of its own. **`withdraw(cx, agent, which)`** takes back what isn't wanted any more, and says whether nobody was given it. If not, it counts as told: go by that, and keep no list of your own.
2. **Whoever speaks with a harness themselves** (no integration with a link that can show a notice) hears `News::Untold(agent)`, calls `takes(cx, agent)` and gives it that as a prompt. Then `was_shown(cx, agent, last)`, also if it was only some of it, or `wasnt_shown(cx, agent)`. If anything is left, `Untold` comes again: at once, or after a failure not before 5 s are over. That a harness took the bytes isn't that it was shown. Whoever has only a terminal types a fixed line there, never the news, and its agent asks with `wait`. What a hook's answer or a `wait` brought is confirmed with `news.seen` on the same link, once it was printed.
3. **Whoever stands above and keeps what an agent asked another one** (`mail`) implements `Answered` and is added to `ABOVE_AGENTS` in `tables.rs`: of one question whether its answer is still to come, is over and what came of it (`ReplyNews`: a text, or why none comes), or is none of this agent's; and whether any is owed. Once one is over, that was told, whatever became of it. Otherwise a `wait` for it would last for ever, or end too early. That goes for a question that its sender takes back, too: an open `wait` has looked once whether an answer is owed, and only what is told ends it.
4. **Whoever has the tabs** implements `Tabs`, is added to `ABOVE_AGENTS`, and says `tab_changed(cx, tab)` once the dot of a tab without an agent is another one, and `tab_went` before it closes or gets an agent. So such a tab can be watched and waited for, by what its dot is then.
5. **What isn't an agent's to know** nobody has to leave out here: watches, `wait` and questions ask `is_shown` themselves, when they are asked for and again when they are told. A text of a conversation loses its secrets in one place (`report::as_it_is_kept`), so use what `activity` has, and never the harness's own words again.

**What the user hears of, and what a caller is offered.** What it takes to use the bell (`activity`), `help` and `state.get` (`toolset`):

1. **Whoever has something for the user** calls `ring(cx, Notice { session, tab, conversation, …, ..Notice::new(kind, title) })`, or `post` for a title and a session. All else is the bell's: no entry for what the user looks at, the newest of a session or job in place of its last one within 10 s, one line of 200 bytes, the event for programs. `News::Rang` tells who shows a banner or plays a sound; `again`: the same thing rang for the same a moment ago. **Whose an entry is, `toolset::shows` says alone:** the view, the list, the counts, what somebody can mark or clear, and the event, now or told again, go by it.
2. **Whoever knows what the user looks at** says `in_front(cx, tabs)` with every tab that they see now in any window or browser, each time that changes and before anything else of that turn; none, if no window is in front. What the bell had of those is read by that.
3. **Whoever sees an agent do something else** asks `kind_of(&from, &to, Turn { ended, just_now, asks, is_anothers })`, and rings if it names a kind. `just_now` is for the one step in which the turn ended: one that failed says so then, whatever the agent is at (work of its own, a question that is open, no quota), and not again later. Only a question that opens in the same step goes before it. Not for Atlas's own agent. That a program ended is said by whoever has the program.
4. **Whoever adds a command** has nothing to do for `help`: it is made of the catalogue, and lists what `authority::offers` lets its reader do now. `Welcome.commands` and the view `actions` are the same list (`views::offered`), and the view moves with the reader's rights: whoever switches an agent's tools subscribes to it. Everybody may see it, and `client`, whatever else they may look at. **Whoever adds rows that `state.get` should have** gives them a place in `At` and an `Of`, which says what a row is of (`toolset/state.rs`): each is asked of the policy by that. **How far away it is, its own id says first** (`id::is_on_another_machine`): what names another machine is there, also if nobody here knows its session or project. The view itself says who is shown what of a row.
5. **Whoever has a command with an `after` of its own** builds it in `toolset` with `Page`: whole rows in the order of their ids, and it stops where the next one doesn't fit the command's budget. One that no answer has room for comes alone. One that is larger than half a frame is told as in the summary, and refused as `too_large` if it has no such form (`Row::shorten`) or is too large even so. So whoever has a row that gathers what came in several messages needs a limit for it at its source, as an outcome has for its warnings (32). Every other command just answers: whoever shows the answer cuts it, by `Entry::budget`.

**What the user set** is asked of `settings`, by the question that somebody has and not by the name of a setting: `keeps_sessions`, `colours`, `asks_to_close`, `notifies`, `atlas_notifies`, `tidies_projects`. `News::Set` says which one changed, and `News::Colours` that terminals look otherwise now (`Look::now`, in `terminal`), also since the system went light or dark. A setting that nobody set has v1's value there and in the view, so no client works one out.

**A token that the user copied** is for no program, so it is nowhere but in this core (`tokens::copied`), and ends with it, however that ends. All others are stored, by their hash, and are good while their programs run. `Own::whose` answers for both.

**Who uses whom is checked** by `scripts/check-rust-domains.py`, in under a second and without compiling. Run it while you work; `check-rust-boundary.sh` runs it in CI. Each refusal says what to do. For you that means:

1. **Name a domain only if it is on your line:** `crate::docs`, `cx.model[Docs]`, `news.of::<docs::News>()`. That goes for a domain in a package of its own, too, which besides needs the package of whoever it names. One that comes before you in `domains!` you can add to your line, and a review sees it. One that comes after you can't be added: the four rules of plan §3.1 say what to do instead.
2. **Your line has what you use, and no more.** While your domain has a `stubs!` it can name what is still to be built. When your last command is built, take off what you don't use. If another lane still builds a part, leave an empty `stubs! {}`. In one that names commands your state comes first: `stubs! { Docs; files: DocOpen; }`.
3. **Parts are private:** `mod text;`, never `pub mod`. What others use stands in your `mod.rs`, or is named there: `pub use text::Text`. A method that a part gives to a type of `mod.rs` is `pub(super)`.
4. **Nobody passes on what is another domain's,** with `pub use` or `pub type`. Whoever needs it takes it from there.
5. **A handler, and its stub, is in the folder of the domain** that has the command in `commands!`.
6. **Of our other crates only data, and what works on nothing but what it is given.** `PURE` in the script lists it; add what else is like that. For the rest a `Work` asks its `Outside`. (Clippy says the same of the standard library.)
7. **What the engine and the views ask of you** is a function in your `FOR_ENGINE` (`engine/above.rs`), never your name. **What you ask of those above you** is a table whose type is your own, like `workspace::AllAbove` or `docs::AllRules`: the top names it in `Above::others`, a test's core likewise (if only an empty one), and `model.given::<AllAbove>()` finds it. `each_who_looks_up_is_given_its_table` (`tables.rs`) has a line for each. Only `launch` may start a program, and only `terminal` speaks to the holder: the script looks that nobody else names what says so, not even in an import.
8. **Tests may name anybody.** What is under `#[cfg(test)]` isn't looked at, and doesn't count as a use.

## 4. What lasts
All `Kept` tables are in one SQLite file, a row of JSON for each row. A unit is one transaction. **If that fails** (a full disk), it depends on what the unit was:

- **What somebody wants** is undone: the command is refused with `disk_full`, and no view moves. A step that wanted to change or begin something is called once more with that as its reason.
- **What has happened** can't be undone: a program ended, a request is over or was refused, the user said no, somebody cancelled, a client is gone. It stays in memory, is *owed* to the store, and goes with the next commit. The core tries that by itself every 5 s. An answer is said although it is owed; if the core is killed before it is stored, the next one says `unknown`, which is true.

Until then `status` says why, and nothing that does more than look begins by itself. A full disk doesn't keep the core from starting either: whoever has one needs it, to be told so.

| The core is killed | In the store | The next one says |
|---|---|---|
| before the commit | nothing | `not_run` |
| after it, before anything left | all of it, the answer too | the stored answer |
| while a request waits for the user's yes | nothing: it had done nothing | `not_run` |
| while it waits for anything else, and has stored or sent something, or something that acts waits for its place | `running` | `unknown` |
| while it has only looked, or changed what ends with the core and nobody noticed (an open `wait`) | nothing | `not_run` |
| while the user is shown a question of an agent's (`Cx::is_noticed`) | `running` | `unknown` |
| after they have answered it (`Cx::answers`) | the answer, in the unit in which they gave it | the stored answer |
| by a power cut | everything up to the last commit after which something acted | begins a new epoch: what is missing is `unknown` |

- **A question that has to outlive the core** is a row of its domain, whose `start` takes it up again.
- **Answers are kept** until the client says that it has them, or an hour after its link. A client that has nothing to come back for, like nearly every CLI call, is forgotten at once. A no of the user's is an answer like any other. A secret and an answer over 64 KiB aren't written down: *it was done, and its answer isn't kept*. An answer with texts of a timeline isn't kept at all, for they can be forgotten meanwhile: whoever lost their link before it came hears the same sentence, and reads anew. One small row for each run of a client stays, so that nobody is told `not_run` of what was let go; one that can't be read counts as *up to everything*.
- **A file of the user's is saved by a worker** (`io::Save`), and only over what it is to replace: what the text began from, or nothing, if there was nothing. `Saved` says what became of it. If another program was there first, nothing is written, and the text stays unsaved.
- **`folders`** holds what a handle stands for that somebody elsewhere was given. It loses a folder with its project, and that is W3-B's to do. Nothing bounds it before.
- **What the holder is told waits for that, too.** If the store lacks what led to it, a start and a release stay here, and so does whatever comes later for the same child. A new link clears them: its list is newer.
- **The holder's mark** (§3.4) is `Process::stored`, after each commit and before anything leaves. W2-E passes it on.
- **A row that can't be read** stays, and its key stays taken. `unread` names it, and whoever finds no row where one is `unread` allows less, never more. Where the difference counts ask `find`, which has three answers: a row, one that can't be read, and none. If that is the count of what was given out (`ids`), the core doesn't start.

## 5. What each reader sees
A view is built for one reader. Tables note who looks at them, so the engine knows what a view was built from, and builds only that again. `See` knows whether its reader is at this machine: `file` gives a path here and a handle elsewhere, `host` and `here` give nobody elsewhere anything, `only_here` nobody but this machine's own window (`OnlyHere`), `words` and `line` leave folders out of a sentence.

- **Everything that is said goes through `See`** by itself: answers, also one that is said again, questions, outcomes, events. In a view, a sentence that may hold a path is `Words`, and only `See` turns that into text. In every test, whatever is sent to somebody elsewhere is searched for several folders.
- **What a program printed loses its secrets before it is kept or shown** (`deckhand_files::secrets`, the one list of what is a secret). What somebody typed for an agent, and a title made of it, goes through `hidden_in_a_prompt`: there a password is told in words, too. What the user answers an agent isn't hidden from that agent: one that asks for a key needs it. It is in no view, no event and no log, and the store has it until it was shown. Whoever takes a text in hides its secrets, once, and not each view: `activity` for a task's output and result, `jobs` for a run's report and log, whoever keeps a service's log, `memory` for each text it reads, the core for its own log, `plugins` for what their programs say.
- **First whole, then hidden, then cut.** `hidden` takes a terminal's escapes out, looks at all of the text and puts a word where each secret was. Only that is shortened: half a token is no token to anybody but its thief. `last_lines` does so for the end of an output, of at most 1 MiB. A text may go through it twice.
- **A secret goes over many lines,** a key as well as a password in quotes. So whoever gets an output in pieces puts them together before they look, and never looks line by line. Where a part is missing, they say so (`Begins::Cut`), and what only that part could explain goes, too. A line that a terminal broke at its edge is one line: the emulator is asked for whole ones (W2-E).
- **An answer names the view that shows what it speaks of** (`needs`). While its client is away, that is the one its next link brings.
- **A window call is a border.** The client has the view of that moment when it is asked, and nothing that comes later takes the place of what came before. So no click comes to a page that has changed since.
- **There is one window: the newer program.** The older is told to close, and is refused with `already_exists` while the newer one runs. One that only lost its link is neither.

**Events** are what happened, for whoever listens. Each command that is meant to change something is told to the others, done or refused, with its code, the things that it names, and its own numbers and yes or no: never a text, however much it looks like an id, nor anything of what goes through to an app. But not `doc.edit` and `agent.report`, which come in streams. Nobody hears of their own commands, nor of the tab and session that they are in: two agents would react to each other for ever. Of an agent that they may not see they hear nothing, and of one that is gone no other agent does. Who may look everywhere may do so on this machine: what is about another one only those hear who reach there. That is so live and for whoever asks for what they missed (`events::hears`), and what an event is about is noted when the command comes, or with `cx.happened`: nobody could tell afterwards whose tab it was that closed. An event's place names the run of the core, so after a restart whoever asks is told that they missed some. Each is also a line for `commands.log` (`Log::happened`); W2-D writes and turns the files.

**What it costs** (Linux desktop, release build, one thread, while others work on it; the middle of 20,000 turns each, eight times over): by `what_turns_cost`, with every domain, a window that sees three views, and an agent, a turn in which nothing is due takes 1.1 to 1.3 µs, a command that changes a stored row 33 to 42 µs, and a question of the agent's 14 to 18 µs, each from its message to the last answer, with the tests' own store and links. For that a turn goes only over the tables of the domains that were opened in it (`Model::each_open`; `Model::check` holds that no other is touched). When it went over all of them, it was 3.3 to 3.8, 94 to 111 and 40 to 48, measured in the same hour. One conversation changed among 10,000 takes 12 ms for each viewer of `history`, about 1.2 µs a row, since the view is built whole and only the row that differs is sent. That is under one frame, and only when a conversation changes. A view that is a list instead of a table by id is *sent* whole: 14 ms and over a megabyte for 10,000 notices, so such a list has to be short (v1's bell keeps 200). With 32 agents that each have 500 pieces of news waiting, one more piece takes 60 µs, and reading all of them at the start 0.1 s. `cargo check` after an edit in one domain takes 0.6 s, a build 1 s, the tests 4 s, with every domain a stub: no reason yet to make `memory` and `library` crates of their own.

## 6. Limits
Each is in the `limits.rs` of its package (`limits!`), with its class and what happens when it is full: the engine's in `deckhand-engine`, a domain's in its own package, and in `deckhand-core` as long as it is in there. Whoever adds one names the test that shows it full, in the proofs of that package: without it the match over `Which` doesn't compile, or `scripts/check-rust-domains.py` refuses it.

| Limit | | When it is full |
|---|---:|---|
| Links | 512 | the new one is refused |
| Messages of one link that wait | 256, or one frame's bytes | that link isn't read on |
| Views that wait for one link | 4 MiB | one whole view takes their place, behind the last call |
| All else that waits for one link | 32 MiB | the link is dropped; its client comes back |
| Requests of one client that wait | 64 | `queue_full` |
| Questions of one caller to the user | 12, unless it is the user | `queue_full` |
| Answers kept for a client | 256, 4 MiB; those of an earlier run count among the 256 | the oldest goes, and its outcome is `unknown` |
| Events kept | 1,024, 4 MiB | the oldest goes, and whoever asks for it is told |
| Agents that ended and have no tab, for whoever started them | 32 | the oldest goes, with its rights |
| Entries of the bell | 200 | the oldest goes |
| News that waits for one agent | 500 pieces | the oldest goes that owes it no answer, and it is told how many did |
| What one task gave, as long as a piece of news names it | 256 KiB | its beginning and its end stay |
| Agents and tabs that one agent watches | 20 | `queue_full` |
| Questions that an agent leaves for its user (`action_item.set`), wherever in its conversation it asked them | 20 that are open or whose answer it hasn't been shown | the oldest open one that it asked elsewhere in its conversation goes; `queue_full` if there is none |
| Those of them that are over: withdrawn, or it was shown the answer | 50 | the oldest goes |
| Panels of one agent | 16, with 200 rows in all | `queue_full`; the rows that are left out, a last one counts |
| Notices that a plugin, an agent or all scripts post | one in 5 s | `rate_limited` |
| Units in one turn | 1,000 | the next turn goes on at once |
| Clients without a link that can come back | 4,096 | the oldest goes, as after its hour |
| Clients remembered | 20,000 | a new epoch. Whoever can still come back stays |
| A core that nobody needs | 10 minutes without a break, while the machine is awake | it ends (`engine/ends.rs`) |
| Workers | files 4, git 4, network 4, programs 8, index 1 | 64, 64, 32, 64, 16 more wait; then `queue_full`. The same work that nobody asked for, twice in the queue, is one |
| A result that was still being read when its agent ended | 5 s | it counts as failed |
| Waiting for a worker's place | 60 s | `timeout`; it never started |

**A question to the user has no end** while whoever asked is still there: the user may take a day.

## 7. Not there, and why
- **No nested command and no handler that waits.** A window or a worker is never waited for inside a turn (U2).
- **No declared sections of a view, no `after_change`, no derived state that is stored.** What follows from the state is worked out where it is read.
- **No list of timers.** Nothing has to be cancelled.
- **No save inside a turn.** A file on a dead network folder would stop everybody.
- **No refusal from `hear`.** News is what has happened. What has to be asked first is asked first: `InTabs`.
- **No two waits in one request.** Whoever needs two things asks for one after the other.
