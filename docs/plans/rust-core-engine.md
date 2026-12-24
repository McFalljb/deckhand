# The engine of the new core

How `deckhand-core` works, and what a lane writes to add a domain (plan [§3.1–3.3](rust-core-rewrite.md#31-two-workspaces-15-crates)). The code here is shortened from code that runs. Its proofs go from the bytes of a message to those of the answer: `engine/proofs.rs`.

## 1. Adding a domain
What a lane does, in ten lines:

1. Your folder, your line in `domains!`, your views in `views!` and your commands in `commands!` are there already, as stubs (`tables.rs`). You edit only your folder.
2. **State:** a table for each kind of thing, in `state!`. `Kept` is stored, `Live` ends with the core, `Loose` is for what can't be copied, like a terminal's screen.
3. **A row is small, or shares what is big** (an `Arc`), and what is stored only grows. Add a line for each new `Kept` table to `stored/<table>.jsonl`.
4. **A command:** take its name out of `stubs!` and write `Handle`: `about` (what it is about, so that the policy can decide), `warns` (what would be lost), `run`.
5. **`run` changes the model and answers.** It may refuse anywhere: the engine takes back what it did.
6. **What takes time:** `return cx.wait(on::…, step)`. A `Step` holds ids, never a copy of the model, and looks at everything anew.
7. **What nobody asked for:** `cx.begin(on::…, step)`, from `hear` or `due`. When you want to be woken, `next` says so, worked out from the state.
8. **Others:** call the domains on your line; tell the ones above with `cx.tell(News::…)`; hear in `hear`.
9. **A view** is a function of `See`. A path is a `Place`, and only `See` turns one into something that can be sent.
10. **Tests:** `engine::testing::Desk` is a core in memory with clients, workers, a clock, a disk that fails and a power cut.

**Simple: the bell** (`activity/notices.rs`):
```rust
state! { pub struct Activity { notices: Kept<NoticeId, Notice> = "notices" } }

pub fn bell(see: &See<'_>) -> NotificationsView {
    let activity = &see.model.activity;
    NotificationsView { unread: activity.unread(), rows: activity.newest_first().collect() }
}
impl Handle for NoticeMarkRead {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.model.activity.notices.change_each(|id, notice| notice.read |= match &self.which { … });
        Ok(Done {}.into())
    }
}
```
**Hard: closing a tab** with unsaved text and a running program (`sessions/close.rs`):
```rust
impl Handle for TabClose {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> { /* the tab, how far away it is, whether anything is lost */ }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let tab = cx.model.sessions.tab(self.tab).ok()?;
        let program = cx.model.terminal.running(tab.child()?)?;
        // The user agrees to the first, whatever the title in the second is by then.
        Some(Warning::new(&(tab.child, program), format!("{program} still runs in {}, and ends with it.", tab.title)))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let closing = Closing { tab: self.tab, unsaved: self.unsaved.unwrap_or_default() };
        if !cx.model.docs.is_shown_in(self.tab) { return closing.go(cx); }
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
        if let Some(doc) = cx.model.docs.lost_with(self.tab)
            && docs::decided(cx, doc, &self.unsaved)? == UnsavedFate::Save            // only the revision that the user saw
        {
            docs::save(cx, doc)?;
            return cx.wait(on::word(SAVE_WAIT), Saved(self, doc));
        }
        let child = cx.model.sessions.tab(self.tab)?.child();
        if let Some(child) = child.filter(|child| cx.model.terminal.running(*child).is_some()) {
            terminal::stop(cx, child);
            return cx.wait(on::word(STOP_WAIT), Stopped(self));
        }
        docs::let_go(cx, self.tab);
        cx.model.sessions.tabs.remove(&self.tab);
        cx.tell(News::TabClosed(self.tab));
        Ok(Done {}.into())
    }
}
// in `hear`, when the terminal says that the program ended: everybody who waited for it goes on
cx.end(exit, |step: &Stopped| step.0.tab == tab);
```
**What isn't about the domain:** 5 lines for a domain with a view, 4 for each command, 7 for each wait. What can be forgotten doesn't build: a command without a handler, one that is about something and has no `about` (`cargo build` and the tests say so, `cargo check` doesn't), a reply of another type, `pending` without a wait.

| `on::` | What comes | |
|---|---|---|
| `work(work)` | what a worker made | `Work` names its pool, its time, and whether it `Acts` or only `Looks` |
| `window(tab, command)`, `call(link, what)` | the client's answer | Whether it acts is known from the command |
| `save(&place, text)` | nothing, in the same turn | |
| `command(command)` | the reply of another command | Section 3 |
| `word(at_most)` | whatever `cx.end` is given | |

## 2. A turn
An event goes in: a link opened, said something, closed or has room again; a job is done; it is time. It is done in one or several **units.** A unit is all or nothing:

> read → *known already?* (its stored answer is said again) → `about`, and the policy decides → `warns` → a question to the user if either wants one → `run` → the domains above hear the news → **one commit** → views → messages → events → what goes to others → the answer

- **The tables remember what a unit changed.** That one record saves it, undoes it, says that it did something, and says which views to build again.
- **What leaves, leaves after the commit.** `Cx` collects it. The commit waits for the drive only if something leaves that *acts*: a click in a page, a prompt, a program. A question, a `git status` or a save doesn't.
- **Each step after a wait is a unit of its own.** Before it, `about`, the policy and `warns` are asked again. What is gone, isn't allowed any more or isn't what the user agreed to, refuses it.
- **After a yes the same is asked again.** If something else would be lost by now, that is a new question. Its sender hears nothing new, since its request waits as before; the users see it in `confirmations`.
- **Everything ends once.** What waits is in one list, and whatever comes first takes it out. A link that closes ends what was asked of it. A job that isn't wanted any more is cancelled, and keeps its place until it has really ended.
- **Too late, and it may have been done, is `interrupted`** and `unknown`, never `timeout`. What came in time is never called late.
- **A mistake (a panic)** costs the one command if nothing was changed yet. Otherwise the core ends, and the next one goes on from the last commit.

## 3. Domains and each other
The list, and the rules for two that seem to need each other, are in plan §3.1. Down goes a call, up goes news: a domain says what happened and doesn't know who listens. Those that have it on their line hear it in the same unit, after the handler, in the list's order. Three places need a word:

- **A proposal is a stored command.** `proposal.approve` waits with `on::command(…)`: the engine does it as the caller's own, just as if they had sent it now, by their rights, for what it is about now, and with a question if something would be lost. So `ledger` names none of those whose changes are proposed.
- **A grant answers in one way:** as a fact in the target. Every command that a grant can cover is about `Is::LibraryItem { granted }` and stands in a domain above `ledger`. Its `about` asks `ledger` whether a grant covers this agent, this act and this item. `decide` can turn an *ask* into a yes with it, and never a *refuse*. A standing approval decides nothing: agents are told it.
- **Another machine's things.** This side's gate decides about a command that names them, by this side's rights. Only then does `machines` pass it on, and no domain here sees it.

## 4. What lasts
All `Kept` tables are in one SQLite file, a row of JSON for each row. A unit is one transaction. **If that fails** (a full disk), the model goes back, the command is refused with `disk_full`, no view moves, `status` says why, and nothing begins by itself for 5 s. A step that can't be stored is called once more with that as its reason.

| The core is killed | In the store | The next one says |
|---|---|---|
| before the commit | nothing | `not_run` |
| after it, before anything left | all of it, the answer too | the stored answer |
| while a request waits for the user's yes | nothing: it had done nothing | `not_run` |
| while it waits for anything else, and has done or sent something | `running` | `unknown` |
| while it has only looked | nothing | `not_run` |
| by a power cut | everything up to the last commit after which something acted | begins a new epoch: what is missing is `unknown` |

- **A question that has to outlive the core** is a row of its domain, whose `start` takes it up again.
- **Answers are kept** until the client says that it has them, or an hour after its link. A secret and one over 64 KiB aren't written down: *it was done, and its answer isn't kept*. One small row for each run of a client stays, so that nobody is told `not_run` of what was let go.
- **The holder's mark** (§3.4) is `Process::stored`, after each commit and before anything leaves. W2-E passes it on.
- **A row that can't be read** stays, and its key stays taken. `unread` names it, and whoever finds no row where one is `unread` allows less, never more.

## 5. What each reader sees
A view is built for one reader. Tables note who looks at them, so the engine knows what a view was built from. `See` knows whether its reader is at this machine: `file` gives a path here and a handle elsewhere, `host` gives nobody elsewhere anything, `words` leaves folders out of a sentence. Refusals and questions go through it by themselves. In every test, whatever is sent to somebody elsewhere is searched for the user's folder.

**What it costs** (Linux desktop, release build, 24 threads): a turn that no view shows takes 4 µs. One conversation changed among 10,000 takes 12 ms for each viewer of `history`, about 1.2 µs a row, since the view is built whole and only the row that differs is sent. That is under one frame, and only when a conversation changes. A view that is a list instead of a table by id is *sent* whole: 14 ms and over a megabyte for 10,000 notices, so such a list has to be short (v1's bell keeps 200). `cargo check` after an edit in one domain takes 0.6 s, a build 1 s, the tests 4 s, with every domain a stub: no reason yet to make `memory` and `library` crates of their own.

## 6. Limits
Every one is in `limits.rs`, with its class and what happens when it is full; a test holds that each has its proof.

| Limit | | When it is full |
|---|---:|---|
| Links | 512 | the new one is refused |
| Messages of one link that wait | 256, or one frame's bytes | that link isn't read on |
| Views that wait for one link | 4 MiB | one whole view takes their place |
| All else that waits for one link | 32 MiB | the link is dropped; its client comes back |
| Requests of one client that wait | 64 | `queue_full` |
| Questions of one caller to the user | 12, unless it is the user | `queue_full` |
| Answers kept for a client | 256, 4 MiB | the oldest goes, and its outcome is `unknown` |
| Events kept | 1,024, 4 MiB | the oldest goes, and whoever asks for it is told |
| Clients remembered | 20,000 | a new epoch |
| Workers | files 4, git 4, network 4, programs 8, index 1 | 64, 64, 32, 64, 16 more wait; then `queue_full`. The same work that nobody asked for, twice in the queue, is one |

## 7. Not there, and why
- **No nested command and no handler that waits.** A window or a worker is never waited for inside a turn (U2).
- **No declared sections of a view, no `after_change`, no derived state that is stored.** What follows from the state is worked out where it is read.
- **No list of timers.** Nothing has to be cancelled.
- **No two waits in one request.** Whoever needs two things asks for one after the other.
