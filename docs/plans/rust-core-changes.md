# Changes from the plan

One line for each change: what, why, where. The newest at the bottom of its list. At the top: anything about an invariant (plan §1) or a
resolved decision (§8) that proved impossible.

## Invariants and decisions that could not be kept as written
None.

## For the user's review
- **Image route of #633:** built as the plan describes, without waiting for a yes (the user's order of 2026-12-22). *(Wave 1 and 3)*
- **Where v2 keeps its notes:** `<main folder>/agent-notes/`, not `memory/notes/` as in the memory design you approved. v1 indexes everything below `memory/` for every project, so after *Go back* private notes would have been open to all. *(§3.16 B)*
- **An agent's `--pin` asks you, except on `Free`.** The approved text said notes from web pages can't be pinned, but the core can't know where an agent got a text. *(§3.16 B)*

## Changes
| Date | What | Why | Where |
|---|---|---|---|
| 2026-12-23 | The early history of `feat/rust-core` is one commit on top of `v0.32.0` | It held local paths, and the repository is public | git |
| 2026-12-23 | Speed is compared with a kept v1 build, run beside v2 on the same machine at the same time, not only with numbers written down once | Numbers from a shared, busy Mac can't be compared weeks later | D7, W6-B |
| 2026-12-23 | Whether Deckhand may look for updates by itself (`checks` in `update.json`) is imported | The plan imported nothing from that file, so a user who had turned it off would find it on again | §4.3, W5-A |
| 2026-12-23 | The window's `editor.json` is used in place, like `ui/` | It is new in 0.32.0 and had no line. The user edits it and may keep it elsewhere through a link | §4.2, W5-B |
| 2026-12-23 | Every other file of the data folder that had no line has one: used in place, made again, left as a record, or gone with v1 | 47 rows of the parity list had no line in the plan to point at | §4.2, §4.3 |
| 2026-12-23 | A data folder still called `pi-desk` is found by v1's own rule | A user who comes straight from 0.25.0 or older still has it there | §4.1, W5-A |
| 2026-12-23 | Process groups that a mod's `exec` left behind (`mod-execs`) are stopped with v1 | No step of the switch knew of them | §4.3, W5-A |
| 2026-12-23 | v2 keeps the rules of v1's new save: swap, look at what came out, put another program's file back, and never write over it when Save is pressed again | 0.32.0 has them (#709); a plain atomic rename would lose the other program's version | W1-C, W3-A |
| 2026-12-23 | #634: v1 has fixed its cause. v2 must still show the time, no key twice in any reply, and that a broken line ends a call at once | 0.32.0 (#709) | §6, W2-C, W4-A |
| 2026-12-23 | The window's own copy of the credential rules has to pass the shared cases too | `deckhand-find` reads and replaces files without the core, and doesn't run `tests/credential-paths/cases.json` today | W5-B |
| 2026-12-23 | Checks that read Odin source and are still wanted are ported before Odin goes: guide coverage, actions against commands, environment reads, no test hook in a release | "Remove the guards" would have dropped them | W6-C, W6-D |
| 2026-12-23 | Memory is designed anew: one kind of note, four commands, one check for every route | The user approved it on 2026-12-22; v1's notes leak between projects and forgotten ones come back | §3.16, D20, W3-D, W5-A |
| 2026-12-23 | v2's notes are in files of their own beside v1's, one file for each owner | v1's format can't say who owns a note, and v1's files must stay as they are for *Go back* | §3.16 B and F, §4.2 |
| 2026-12-23 | A shell that is still starting has a state of its own | v1 takes it for a running program: a needless question on closing, and sent text refused | §3.2, W1-B, W2-E, W3-B |
| 2026-12-23 | One copy of the credential rules, used by core and window | Two copies must agree, and only one was tested | W1-C, W5-B |
| 2026-12-23 | An almost empty `workspace.json` beside one that v1 set aside stops the import and asks | v1 starts empty when it can't read the file, so the import could have lost every project | §4.4, W5-A |
| 2026-12-23 | `deckhand diagnostics` prints real logs | v1's reads a file that nothing writes | W2-C |
| 2026-12-23 | A Linux machine does the builds and tests that aren't Mac-only | The build Mac is shared and in use | §7 |
| 2026-12-23 | Import: everything is staged in one folder, then published by renames in a fixed order, and each can be repeated | Plugins and notes were written outside the staged folder, so a crash could leave half of them | §4.4, W5-A |
| 2026-12-23 | The data folder is chosen once, before anything is stopped, and the switch record gets a phase `started` | v1's rule asks whether a holder runs, so its answer changes when the switch stops that holder | §4.1, §4.4, W5-A |
| 2026-12-23 | The switch record watches only what v1 alone writes | v2's own jobs would have looked like v1 activity and paused themselves | §4.4, W5-A |
| 2026-12-23 | Forgotten notes are taken over from the store that an import replaces, and v1's `FORGOTTEN.md` is read first | Taking over from v1 again would have brought them back; v1 also keeps their text in `ARCHIVE.md` | §3.16 B and F |
| 2026-12-23 | A note whose scope is unclear, or names several projects, is `unknown` | A private line of `USER.md` would have become a note for everyone | §3.16 F |
| 2026-12-23 | The importer finds v1's notes by v1's own write rule | The Memory setting points to a second folder to search, not to where v1 writes | §3.16 F, §4.2 |
| 2026-12-23 | The holder's children are followed after it is stopped, and a conversation isn't resumed beside a living agent | v1's holder only sends `SIGHUP`; two agents could have written to one conversation | §4.5, W5-A |
| 2026-12-23 | The yes to the switch covers the list shown; new work asks again. A Linux core without its unit is stopped directly | v1 goes on working while the screen is open, and can run without systemd | §4.5, W5-A |
| 2026-12-23 | Copilot's history is imported. An Undo that v1 left half done keeps its files off. All jobs pause when a cost can't be read and a limit is set | Not covered before | §4.3, §4.4 |
| 2026-12-23 | Deckhand's two old jobs are skipped by hash at every scan; no job note is rewritten | Leaving them out of the import alone would not have stopped the next scan from finding them | §3.16 F, §4.4 |
| 2026-12-23 | Memory ids carry a revision; `search` without words lists chats; `open` takes skills, ranges and v1's references | An agent could have overwritten a text it hadn't seen, and four v1 uses had no replacement | §3.16 A, W3-D |
| 2026-12-23 | The one memory check knows accounts, tool output and callers from other machines; every job run has an identity | The owner alone couldn't keep v1's limits for linked projects and accounts | §3.16 C, W3-D |
| 2026-12-23 | A shell counts as `AtPrompt` only on evidence, else `Unknown` | Silence would have sent text to a startup file's `read` | §3.2, W2-E |
| 2026-12-23 | Checks of Wave 2 that needed later lanes use scripted partners and are repeated later; the scene map belongs to the orchestrator | They couldn't have passed in Wave 2 | §7 |
| 2026-12-23 | A newer Chromium build means built later *and* of a higher version | 158.0.7 is older than 156.0.35 and lacks its fixes | W0-F |
| 2026-12-23 | Browser tabs are offline in test mode by themselves | v1's window needs a variable for it, and scenes forgot it | W5-B |
| 2026-12-23 | A parity row that names a scenario closes only with a recorded pass on v2 | The check took a pass on v1 for enough | §5.1, W2-C |
| 2026-12-23 | An almost empty `workspace.json` beside one set aside stops the import, whatever the times say | v1 saves the empty one after setting the bad one aside | §4.4 |
| 2026-12-23 | Stdio agents: byte offsets both ways, the core confirms what it stored, only the attached core asks for an upgrade, a mark of the store | U10: confirming only at a message's end deadlocks on a large one, and message numbers in the holder weren't needed | §1, §3.2, §3.4, §4.1, W1-B, W2-A, W2-B, W2-E |
| 2026-12-23 | After a reboot, a restore or a cleaning of old ids the store begins a new epoch; a missing id of an earlier one is `unknown` | A power cut can take back unsynced commits, and `not_run` would then be a false promise | §3.4, W2-A |
| 2026-12-23 | The baseline moves along with new v1 releases, with a last comparison before the Odin code goes | The user: no v1 feature or fix after v0.32.0 may be missing | W6-D |
| 2026-12-23 | §3.13: v1's confirmation mode `trusted` becomes `Allow`; scripts keep rows of their own; five command names from W1-A are in `known` | v1 never asks the user about a `trusted` caller either; without rows for scripts their settings would be lost | W1-A, W5-A |
| 2026-12-23 | `scripts/check-linked-libs.sh` reads Linux programs too, `scripts/check-rust.sh` has a step `links` that CI runs on both systems, and `deckhand-os` tells the linker to take macOS's own libiconv (W6-C's acceptance names the check) | v0.32.0 and v0.32.1 didn't open on Macs without nix. v2's programs would have had the same fault as soon as they used the `libc` crate: a holder with one such call loaded `/nix/store/…/libiconv.2.dylib` | all, W6-C |
| 2026-12-23 | At most one full flush of the drive for each operation, held by a counter in the tests (§3.2) | On a Mac `sync_all` flushes the whole drive for every program: a test loop slowed every small file there for almost an hour | W1-C, W2-A, W2-B, W3-A |
| 2026-12-23 | §2: Tree-sitter is used from a copy with one changed line, `vendor/tree-sitter/rust/` | 48 KB of text with very many syntax errors took it 5 to 21 GB in one step that nothing can stop. With the line: 44 MB and 0.2 s | W1-D |
| 2026-12-23 | §7: one design review of v2's commands before the agent catalogue is written, and one more question for every later lane's reviewer: what is shaped only by how v1 did it? | The user: v2's commands fit the new design and don't blindly take over everything v1 had. 314 of v1's 468 command rows are `kept`, mostly one to one, and no check had asked whether a command should exist | W1-A, and all later lanes |
| 2026-12-23 | §2: the window is built with the same copy of Tree-sitter, and a test on each side (core and window) holds a memory limit. v1 and `main` get no patch of their own. **When a new Tree-sitter version comes:** run both tests against it without our line. If they pass, they fixed it: delete `vendor/tree-sitter/rust/` and both `[patch.crates-io]` entries (root and `window/Cargo.toml`). If not: take the new published crate, carry the line over with `deckhand.patch`, and compare patched and unpatched over real files again. An entry for another version than the lockfile's is only a warning of Cargo's, so don't go by a green build | The user: "patch it as part of this work". The window has the flaw too, in the editor, the brackets and the symbols | W1-D, window |
| 2026-12-23 | §3.4: a request id holds the epoch of the store that its client was welcomed to: `req_<epoch>_<client>_<number>` | A command, the question about its outcome and a second try of it all say so now, without a field of their own. A missing id of an earlier epoch is `unknown`, and such a command isn't started | W1-A, W2-A |
| 2026-12-23 | §3.7: whatever the core takes from somebody can be passed on. Somebody else's JSON may be nested 64 deep, as in v1, and the messages around it have room for more | A plugin's value could be taken and then be unreadable for whoever it was for | W1-A |
| 2026-12-23 | A document says which revision its file has as `saved`, and nothing if the file has none of them. `unsaved` in the protocol crate is the one rule, for Rust and TypeScript | After *Keep mine* the revision that was saved last looked like the one on the disk | W1-A, W3-A, W5-B |
| 2026-12-23 | §3.7, commands: `app.quit` is `quit` | `app.*` is about the programs in app tabs | W1-A |
| 2026-12-23 | Commands that can be about all of something name what they are about: this one, or `{all: true}`. Neither is refused. (`job.stop`, `job.pause`, `job.resume`, `job.mark_read`, `plugin.disable`, `plugin.reload`, `plugin.style_clear`, `skill.trust`, `skill.adopt`, `agent.profile.adopt`, `project.forget_missing`, `notice.mark_read`, `doc.close`, `comment.send`, `library.instruction_apply`, `agent.unwatch`) | Without an id they were about all jobs, all plugins, all skills. Leaving something out never makes a command do more now | W1-A |
| 2026-12-23 | Standing approvals have commands of their own, `standing_approval.add` and `standing_approval.revoke`. They were two kinds of `policy.set` | They tell agents what the user approves and don't change their permissions, and `policy.set` does nothing else than that | W1-A, W4-D |
| 2026-12-23 | `subagent.*` is `agent.profile.*`, and `delete` is `remove` | It was about what a subagent can be started as, not about one that runs. Removing one can be undone | W1-A, W4-C |
| 2026-12-23 | `files.*` and `view.page` are `file_tree.*`, and so is the view. `file.reveal` is `file.reveal_outside` | `file.reveal` and `files.reveal` did two different things | W1-A |
| 2026-12-23 | `changes.stage` and `changes.unstage` take a `hunk`. `changes.stage_hunk` with its `unstage` is gone | A part of a file is staged or not, like a whole one | W1-A |
| 2026-12-23 | `pane.split` says what the new pane begins with: a tab that moves there, or a shell | A forgotten tab started a program | W1-A |
| 2026-12-23 | `session.search`, `session.info`, `agent.rename`, `agent.move` and `agent.receive` are `conversation.search`, `info`, `rename`, `resume_copy` and `receive_copy` | A conversation outlives its session and its agent. What went to another machine was a copy | W1-A |
| 2026-12-23 | `home.*` is `atlas.*` | It is Atlas everywhere else | W1-A |
| 2026-12-23 | `agent.rule_*` is `agent.rule.*`, and `reject` is a command beside `approve` | In a list of commands, a rule that was turned down looked like one that was approved | W1-A |
| 2026-12-23 | `job.edit` is `view.job_form`, `job.enable` is `job.set_enabled`, `job.delete` is `job.trash` | The first opens a form, the second also switches off, the third moves a note to the Trash and keeps what is known of its runs | W1-A |
| 2026-12-23 | Each question of a page has an id, which `browser.answer_*` names. An answer to an earlier question is refused as `gone` | A late yes went to whatever the page asked by then | W1-A, W3-E |
| 2026-12-23 | `library.instruction_plan` only reads. `library.instruction_apply` writes, for one harness or all | One argument made the difference between looking and writing files | W1-A, W4-C |
| 2026-12-23 | `usage.set` is `usage.set_sources` and names its harness | It meant Claude Code without saying so | W1-A, W4-H |
| 2026-12-23 | `web.set_listen` takes an address, or `{all_interfaces: true}` | An empty text opened Deckhand to every interface | W1-A |
| 2026-12-23 | New: `agent.watch` and `agent.unwatch`. An agent is told once when another one finishes, needs the user or ends | v1's `desk_watch`, which had no command here. A new run of the core goes on with every watch, or says that it ended | §3.14 D, W1-A, W2-H |
| 2026-12-23 | New: `plugin.approve_remote_panel` and `plugin.revoke_remote_panel`, at this machine's window alone | §3.10 E has that approval, and nothing could give it | W1-A, W4-I |
| 2026-12-23 | New: `atlas.draft` puts what is known of a conversation into Atlas's prompt, without sending it. The user's alone | v1's `session_info` could, and `conversation.info` can't: it only reads | W1-A, W3-D |
| 2026-12-23 | What the user may do from a browser is `Never`, `AsksHere` or `May`. A browser asks for `worktree.remove`, and the user agrees at the window | As in v1. In the table it was either refused or done | §3.13, W1-A |
| 2026-12-23 | The proof about whom a skill or a tool is meant for is gone until W4-C has the function it is about, and is written with it: a scope that can't be read is meant for nobody, and a narrower one for nobody new | Nothing of the program held it, so it proved only itself | W4-C |
| 2026-12-23 | §3.1: a check in W2-A says which domain of the core may use which, without circles. How long a function is stays a reviewer's question | The user asked whether the code is split up cleanly. The crates' borders were checked by a script, those inside the core by nobody, and most of v1's 173,000 core lines come to that one crate. TigerStyle's limits are a guide to them, not a gate | all, W2-A |
| 2026-12-23 | The parity list and the kept v1 programs stand at `v0.32.3`: 104 items are new, 73 changed and 4 gone, and three behaviours that no item says. Four rows about the sandbox's tests were looked at again: two of v2's tests count computing time now, as v1's do. Line numbers in the plan and the list are still `v0.32.0`'s | v0.32.3 changed what the user notices: browser tabs, the sidebar, adding a project, the Explorer, comments. v0.32.1 and v0.32.2 had not | §5.1, W1-F, W2-D, W2-F, W3-A, W3-B, W3-E, W5-B, W5-F |
