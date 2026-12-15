# Polish plan: a top-tier harness control plane

This plan follows the user's direction of 2026-12-14. It builds on the parity audits
([PARITY-ACTIONS.md](PARITY-ACTIONS.md), [PARITY-SURFACES.md](PARITY-SURFACES.md)), the Study 06 and
Phone 03 demos, and `Web-and-Phone.md`. **Done** means it works on native, desktop web and phone,
with a test that fails without the change, and measured click-to-visible latency.

## Goals (the user's list)

1. Starting a session in a project, and adding a project, are easy.
2. Opening a Dry Dock is easy, and the UI explains what a Dry Dock is and how it works.
3. Opening chats is easy, and chats can be searched. The same applies to projects and sessions.
4. The IDE opens on anything, anywhere. Any folder or file opens as an ad-hoc workspace, listed
   under Recent folders and promotable to a project. Inside a session, the IDE belongs to that
   session's project.
5. The active session's project has tabs at the top of the center area: Session · IDE · Jobs ·
   Tools · Settings, scoped to that project.
6. Settings work as a real control plane across harnesses: what's installed, accounts, models,
   flags, and instructions, skills, crew, MCP and extensions per scope (global, project, harness).
   Settings also show what applies to this tab, and where each value comes from.
7. Remove the self-improving harness. **Atlas stays**: its chat, the memory notes and search tools,
   skills/instructions/crew editing, jobs, and the Inbox for approving agent edits to settings.
8. Everything else a best-in-class control plane needs (see Wave 3).

These constraints apply throughout:

- Lua defines all presentation, and hot reload stays reliable.
- Projections never run git or file listings on the frame.
- Desktop web is almost identical to native. The phone is a trimmed version.
- Platform exceptions are named and agreed with the user.

## Performance rules (every lane)

- **Measure input → first new tree drawn** with the `LAT` probe (`/tmp/dh-preview/lat-probe.patch`), on an
  optimized build, against v0.25.0. Report numbers; don't gate on them.
- **No synchronous filesystem, git or process work in `select`/projection.** Use cached, worker-backed
  sources that bump `state.version` when they finish.
- **A component subscribes only to the views it draws.** No hidden mounted components; nothing in the
  sidebar subscribes to all of `status`.
- **Large lists are paged or windowed within the 16 KiB IR limits.** Per-view JSON is rebuilt only when its
  inputs change (`version` stamps).
- Each lane reports projection cost (µs per view) for the views it touched.

## Wave 0 — finish and land the parity round (in flight)

| Lane | Run | Remaining |
|---|---|---|
| W web effects | `051b723b` | Dispatch through the browser link, `web_result`, relative-path files, restored web controls |
| S sidebar | `a2b945d9` | Web focus groups, `set_sidebar_view`, ⌥⌘1–6 fallback, picker wrapper, filters |
| P palette | `6c7cdc3a` | Quick Open fixes, web palette = native action set (`ui_palette.odin`), file search on web |
| F forms | `ad75db2e` | Forms that reopen by themselves, owner/folder, Setup all-or-nothing, v0.25.0 job-sheet features, web read-only + note route |

Then:

- Integrate into `feat/ux-integrate-1`.
- Run the full unit, Lua and web suites and the changed scenes.
- Run cross-provider reviews (two for W, since it is authority work).
- Fast-forward `feat/programmable-ide`.
- Swap the preview to an optimized build.

## Wave 1 — the core flows (4 parallel lanes, each in its own worktree off the integrated branch)

### L1 Remove the self-improving harness

Remove:

- `atlas_cases*`, `atlas_case_sources`, `atlas_problems`, `atlas_investigate`, `atlas_fix_session`,
  `fix_worktree`, `atlas_replay_eval`;
- `loop_*` (candidates, challenger, findings, fix runner, outcome, phone merge, rpc);
- `papercuts`, `pattern_synthesis`, `recurring_corrections`;
- `runtime_policies` and `policy_check` (policy proposals), and the undo-rate auto-pause;
- end-of-session reviews and memory auto-curation (`memory_curate`);
- the Atlas Cases tab and the learning cards in the Inbox;
- Settings rows "Atlas learns", "Atlas learning model…", "Investigator model…" and the learning
  switches;
- the bundled tools `papercut_report`, `atlas_problems` and `atlas_case_get` from the pi, Claude Code
  and Codex integrations;
- GUIDE "How Atlas learns", plus every reference to the removed parts.

Keep:

- Atlas chat and its page;
- memory notes, search and the `memory_*` tools;
- skills, instructions and crew editing;
- jobs and mods;
- the Safety Dial, and the Inbox for `customization` proposals.

Contracts:

- `schema/released-*.json` is grow-only. Removed command and field names stay in the wire schema,
  and their commands answer `retired`. The `retired` path gets a test.
- Persisted files from the removed features stay on disk. They are ignored, never deleted.
- `HOLDER_REV` is bumped only if `src/holder*` or `src/trust` changes.
- The lane reports lines removed and the effect on build and test time.
- Two reviewers check it (persistence, commands, cross-component contracts).

### L2 Launch flows: sessions, projects, chats, search

**New… menu** (Bridge, ⌘N, palette). Entries:

- New session in [project];
- New chat;
- New Dry Dock;
- Add project…;
- Open folder…

One keystroke path for each.

**New session dialog (Study 09).**

- Project, harness, account, template and flags.
- Remembers the last choice.
- Enter starts.
- Shows the target machine.

**Projects (Study 10)**: a fast finder.

- Search by project, branch or machine; filters All / Pinned / Remote.
- The detail panel offers New session / IDE / Jobs / Tools.
- Lists Open now and Recent sessions, with Resume on each.
- Create Dry Dock; New chat.

**Add project.**

- Folder picker, or a pasted path.
- Discovered repositories under the main folder and common roots, found by the worker and
  cached.
- Recent folders, with promote-from-ad-hoc.

**Chats page (Study 11).**

- Search across chat history (title and content via the memory index), with harness filters.
- New chat; Resume.

**History search and resume** across all projects and chats, from the palette and the Projects
finder.

### L3 Workspace: project tabs and ad-hoc IDE

**Project tabs** at the top of the center area: Session · IDE · Jobs · Tools · Settings.

- The tabs follow the active session's project, or the selected project or workspace.
- Counts and badges.
- Each tab keeps its state when you switch.

**Project Settings tab.**

- This project's overrides: default harness and account, flags, instructions, skills, crew, MCP,
  extensions and env.
- Each value shows where it comes from (global, project or harness).

**Ad-hoc IDE.**

- Open folder… / ⌘O / Open file / drag-in / palette "Open folder in IDE" open an IDE workspace on any
  folder or file without adding a project.
- These show in Recent folders, with "Add as project" to promote one.
- Inside a session, IDE = that session's project.

### L4 Dry Docks made obvious

A Dry Dock starts one session with folders from several places: Clone, Worktree, Copy or Symlink.
It is a way to start work, not a lifecycle. There are no ship or scrap flows (see
`Dry-Dock-and-Tools.md`).

- **The yard (Study 07):**
  - a hero card ("One session, multiple folders"), with Create Dry Dock and Try an example;
  - search across docks, folders and agents;
  - dock rows with harness and folders, plus Open.
- **The inspector:**
  - the dock's folders, each with its mode badge, and an "Edits affect the original" warning on
    live modes;
  - Open session, Resources and Tools.
- **Create (Study 08):** at most 2 clear steps, with live-write acknowledgement and a preview.
- **Templates:** saved setups, plus "Discover existing…" for docks already on disk.
- **Entry points:** New…, Projects and the palette.
- Closing a dock's session is an ordinary session action, with Reveal in Finder.

## Wave 2 — control plane and attention (4 lanes)

### L5 Settings control plane

- **A harness matrix** (pi, Claude Code, Codex, Antigravity, Copilot) showing:
  - install and version state;
  - accounts and the default account;
  - default model and thinking level;
  - default flags;
  - instructions mode (inherit/append/replace);
  - skills, crew, MCP and extensions counts per scope.
- **All workspace tools and Tool library (Study 14/15):**
  - an inventory showing what's active where;
  - trace one tool's defaults and overrides;
  - Manage tools.
- **"What's applied to this tab" popover:** the effective instructions, skills, flags, model and
  account, each with its source.
- **Every Settings page edits in place:** Policies (the safety dials that remain), Mods, Skills,
  Instructions and Crew. No copy-only pages.

### L6 Attention and switching

- Needs-you flow, answer modal (Study 16), notifications, quick switch (Study 12).
- Keyboard-first throughout: ⌘1–9, ⌥⌘1–6, Next, J/K.

### L7 Visual polish against the demos

- A side-by-side pass over all 16 references and Phone 03, covering spacing, type, icons, empty
  states, loading and error states, hover and focus rings, and light/dark.
- Native, desktop web and phone screenshots go in `/tmp/dh-preview/polish/`.

### L8 Performance

- Profile every view projection and Lua `select`.
- Cache per-view JSON by input stamps.
- Window long lists.
- Cut palette actions-JSON cost.
- Measure ⌘K, ⌘P, ⌘N, project switch, tab switch and session launch.
- Report before and after numbers next to v0.25.0.

## Wave 3 — beyond the list (proposed; the user approves which go in)

- **Session overview cards:** harness, model, account, cost/usage, last activity and status. One
  glance shows every running agent across harnesses and machines.
- **Cross-harness usage and cost dashboard** (extend `usage.lua`): per account, per project, per
  day.
- **Harness health:** auth expiry, update available, version drift across machines, with one-click
  fixes where a core command exists.
- **Session templates:** saved launch presets combining harness, model, flags, instructions and
  crew, usable from New….
- **Handoff:** continue a session in another harness or on another machine, from its menu.
- **Bulk session actions:** close idle sessions, archive finished ones.
- **First-run Setup** that detects every installed harness and account and imports existing
  instructions and skills (adoption paths, todo #15).

## Acceptance (end to end)

1. Unit, Lua and web suites are green.
2. All 64 scenes are green (no `paid` tier).
3. The visual parity set shows native, desktop web and phone next to the references.
4. Latency table, optimized build against v0.25.0.
5. GUIDE, UI-API, LEDGER and PROTOCOL are updated.
6. Cross-provider reviews are resolved; at most 2 rounds per lane, then a simplifier.
7. `feat/programmable-ide` is updated locally. Nothing is pushed or merged into `main` without the
   user's go-ahead.
