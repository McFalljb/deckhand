# The engine of the new core

How `deckhand-core` works, and what a lane writes to add a domain (plan §3.2, §3.3). The code here is shortened from code that compiles, and both examples run from the frame to the answer in `engine/tests.rs`. **Not built yet:** `Loose`, the stored answers' second life (section 4), `See`'s paths (section 5), hello, tokens, limits, slow clients, and the other domains' stubs.

## 1. A turn
```rust
pub enum Event { Said { link, bytes }, Closed { link }, Done { slot, made }, Deadline }          // W2-E adds the holder's news
pub trait Io: Clock + Storage + MessageBus + Process {}                                          // commit, save · send, send_view, replace_views · start, cancel
impl Core { pub fn turn(&mut self, event: Event) -> Result<(), Broken>; pub fn next_deadline(&self) -> Option<Moment>; pub fn check(&self); }
```
**A command, from the frame to its `result`:** read → *known already?* (its stored answer is said again) → `about` and `decide` (authority) → `warns` (what would be lost) → a question to the user if either wants one → `run` → the domains above hear the news → **one commit** → views to every link → what goes to others (calls, jobs, events) → `finished` or `result`.

- **All or nothing.** The model is made of tables that remember what the turn changed. That one record saves the turn (only those rows), undoes it, says that it did something (for the panic rule), and says which views to build again. A refused command has changed nothing: the engine undoes it. The exception is a turn that wrote a file of the user's.
- **What goes out, goes out after the commit.** `Cx` collects it. If anything is in it, the commit is synced, so no domain can forget that either.
- **A request that waits** has a `Step` and a deadline. When what it waits for comes, or never will, the step runs in a turn of its own. Before it does, `about`, `decide` and `warns` are asked again: a target that is gone, or isn't what the user agreed to, refuses it.

## 2. Adding a domain
**Simple: the bell.** Its state, a view, a command (`activity/notices.rs`):
```rust
state! { pub struct Activity { notices: Kept<NoticeId, Notice> = "notices" } }                   // `Live` instead of `Kept`: not in the store
pub enum News {}
impl Domain for Activity {}

pub fn bell(see: &See<'_>) -> NotificationsView {
    let activity = &see.model.activity;
    NotificationsView { unread: activity.unread(), rows: activity.newest_first().collect() }
}

impl Handle for NoticeMarkRead {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.model.activity.notices.change_each(|id, notice| {
            notice.read |= match &self.which {
                OrAll::All(_) => true,
                OrAll::This(NoticesOf::Notice(one)) => one == id,
                OrAll::This(NoticesOf::Session(session)) => notice.session == Some(*session),
            }
        });
        Ok(Done {}.into())
    }
}
```
**Hard: closing a tab** with unsaved text and a running program (`sessions/close.rs`):
```rust
impl Handle for TabClose {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> { /* the tab, how far away it is, whether anything is lost */ }
    fn warns(&self, cx: &Cx<'_>) -> Option<String> {
        let tab = cx.model.sessions.tab(self.tab).ok()?;
        let program = cx.model.terminal.running(tab.child()?)?;
        Some(format!("{program} still runs in {}, and ends with it.", tab.title))                // the engine asks the user
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let closing = Closing { tab: self.tab, unsaved: self.unsaved.unwrap_or_default() };
        if !cx.model.docs.is_shown_in(self.tab) { return closing.go(cx); }
        // The window sends what was typed and isn't here yet, and then answers.
        cx.ask_window(self.tab, DocState { target: DocTarget::Tab(DocInTab { tab: self.tab }) }, closing)
    }
}
#[derive(Debug)] struct Closing { tab: TabId, unsaved: Vec<DocDecision> }                        // ids and what the caller said
#[derive(Debug)] struct Stopping(Closing);
impl Step for Closing  { type Came = DocStateReply; type Reply = Done; fn go_on(self, cx, came) -> Outcome<Done> { came?; self.go(cx) } }
impl Step for Stopping { type Came = Exit;          type Reply = Done; fn go_on(self, cx, came) -> Outcome<Done> { came?; self.0.go(cx) } }

impl Closing {
    /// As far as it gets now. It looks at everything anew, so what was typed while the program ended isn't lost.
    fn go(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if let Some(doc) = cx.model.docs.lost_with(self.tab) {
            docs::settle(cx, doc, &self.unsaved)?;                                               // only the revision the user saw, else `unsaved_changes`
        }
        let child = cx.model.sessions.tab(self.tab)?.child();
        if let Some(child) = child.filter(|child| cx.model.terminal.running(*child).is_some()) {
            terminal::stop(cx, child);
            return cx.wait(STOP_WAIT, Stopping(self));
        }
        docs::let_go(cx, self.tab);
        cx.model.sessions.tabs.remove(&self.tab);
        cx.tell(News::TabClosed(self.tab));
        Ok(Done {}.into())
    }
}
// in `hear`, when the terminal says that the program ended:
cx.end(exit, |step: &Stopping| step.0.tab == tab);                                               // everybody who waited for it goes on
```
**What isn't about the domain:** 5 lines for a domain with a view, 4 for each command (its `impl` and `fn run`), 7 for each wait (its `impl Step`). In shared tables one line each in `domains!` and `views!`, and the command's name in `commands!`; I put all of them there now, with stubs, so a lane edits only its own folder. What can be forgotten doesn't build: a command without a handler, one that is about something and has no `about` (a build and the tests say so, `cargo check` doesn't), a reply of another type, `pending` without a wait.

## 3. Domains and each other
```rust
domains! { docs: Docs []; terminal: Terminals []; activity: Activity []; sessions: Sessions [Docs Terminals Activity]; … }
```
- **Down, by a call.** A domain calls the functions that those on its line offer. A table's name is private to its domain.
- **Up, by news.** A domain says what happened with its own `News` and doesn't know who listens. Those that have it on their line get it in `hear`, after the handler, in the same turn: in the order it was said, and to each in the order of the list.
- **One list for both,** and each stands below what it uses, so there are no circles. Nothing else connects two domains. Part 3's check holds the list against the sources.

## 4. What lasts
A `Kept` table is in one SQLite file, a row of JSON for each of its rows. A turn is one transaction. **If that fails** (a full disk), the model goes back, the command is refused with `disk_full`, no view moves, and `status` says `not_saved`. A row that can't be read ends the start; it never counts as none.

| The core is killed | In the store | The next one |
|---|---|---|
| before the commit | nothing of the turn | says `not_run`. If the turn wrote a file, `started` was committed just before that: `unknown` |
| after it, before anything went out | all of it, the answer too | says the stored answer. A start is a row with its child's key, and the domain's `start` settles it with the holder |
| while a request waits for the user's yes | `waits` | says `not_run`: it had done nothing |
| while it waits for anything else | `running` | says `unknown`. A question that has to outlive the core is a row of its domain, whose `start` takes the request up again |
| by a power cut | every synced commit; the last others perhaps not | begins a new epoch: what is missing is `unknown` |

Answers go when the client says `received`, or an hour after its link; one small row for each run of a client keeps that they were there, until the next start with a new epoch.

## 5. What each viewer sees
A view is a function of `See`: the model and who looks. Tables note who reads them, so the engine knows what a view was built from; no list of it can be wrong. Rows hold a path as a type of the core's own, which only `See` turns into a `FileArg` (the path here, a handle elsewhere) or a `HostPath` (nobody elsewhere), and only `Cx` makes from what a client sent. So a view can't be written that forgets it. For paths inside texts there is `see.words`, and `check` looks for every known path in what a client elsewhere was sent.

## 6. Not there, and why
- **No `Runtimes` beside the `Model`.** An emulator is in a third kind of table, `Loose`: never stored or undone, but it counts for the panic rule and for views. One place to look instead of two.
- **No declared sections of a view, no `after_change`, no derived state that is stored.** What follows from the state is worked out where it is read.
- **No list of timers.** A domain says when it wants to be woken (`next`), from its state. Nothing has to be cancelled.
- **No two waits in one request, and no step inside another turn.** Each ended request gets a turn of its own, at once and in order.
- **No changes of single rows in a view's builder.** A moved view is built whole, and only the rows that differ are sent. I measure it with 10,000 conversations; if it is slow, that view gets its rows by key.

## 7. To decide
1. The two examples stay as the first lines of `activity` and `sessions`, and the engine's tests use them. (Otherwise they become test-only domains.)
2. The window answers a `doc.state` call only after it has sent all that was typed. That is a sentence for the protocol crate.
3. Changes to the plan: §3.2 loses `rt: Runtimes` and `after_change`, and "a refused command changes nothing" is new. §3.9 rule 1 loses "a selector declares the sections it reads".
