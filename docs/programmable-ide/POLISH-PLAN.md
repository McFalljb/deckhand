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

- Before 1.0 remove obsolete window/core commands and fields, then deliberately re-cut
  `schema/released-v1.json`. A former name gets the usual `unknown command` error.
  The session-holder handshake (`schema/released-holder.json`) stays frozen.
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

**Follow-up profile (`907cd2ea`).** Optimized build, six projects, fake agents, 40 opens
per run after warm-up. Times below are p50 / p99 in ms; at this sample size p99 is the
slowest sample, not a stable estimate.

- Native Settings (separate core, ⌘, to first drawn tree): **9.89 / 17.93**. View sync
  took 5.95 / 11.63, including 3.18 / 6.18 in `host_update`. Projection itself took
  0.46 / 1.12 and the passive harness check 0.34 / 0.70.
- Desktop web palette (loopback Chrome, Bridge search click to DOM): **15.7 / 21.5**;
  next task **18.5 / 24.6** (not a paint timestamp). A second, instrumented run saw
  **16.3 / 50.1** to DOM. The ~84 KB tree message arrived at 7.9 / 42.0 and the
  remaining work to DOM took 7.9 / 10.0. The tail moved before the message arrived.

Neither profile identified a single local change worth making. These are measurements
of the same code, not a before/after speedup.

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

## Wave 4 — design system and whole-product polish (same release)

Source: the independent audit `~/Documents/Deckhand-UX-Review/Deckhand-Polish-Audit.{md,html}`
(2026-12-15). Its eight findings are examples of a standard, not the whole list. Every Lua screen,
component, dialog, menu, inspector, toolbar, sidebar, form, settings page, workflow and state is
audited and polished. The work goes through shared tokens, primitives and a shared Lua kit, not
per-component styling. Desktop Study 06 and Phone Study 03 stay the design direction.

Decisions (user, 2026-12-15):

- Phone: verify in Chrome device emulation (touch, safe areas, landscape, keyboard resize). At the
  end, the user runs a short checklist on a real phone.
- Themes: all four bundled themes (study06, ghostty, graphite, warm) are fully designed in light
  and dark.
- The user's interactive preview stays walled off: fake agents, no SSH. Verification uses fixtures
  and fake agents only.
- Screenshots and the final report live next to the audit:
  `~/Documents/Deckhand-UX-Review/Deckhand-Polish-Report.html` plus `polish-report/`. Never in git.

### The eight findings (each verified on the current branch before changing it)

| # | Finding | Owner lane |
|---|---|---|
| F1 | Every phone action is honest: no fake Pause; "Close tab…" not Stop; real shell output or a link | P-Inspector |
| F2 | Questions are separate from execution state: "1 working · 1 waiting"; Draft beside the task | P-Inspector |
| F3 | Context is a destination, not a toggle; the heading names the active agent; process health ≠ activity | P-Inspector + P-Desk |
| F4 | The run is distinct from its schedule: Stop run (square), Pause/Resume schedule | P-Pages |
| F5 | The session list stays still: stable search and filters, attention doesn't reshuffle rows | P-Desk |
| F6 | Settings readable before editable: quiet account list, Default badge, row menus, inline errors | P-Settings |
| F7 | The empty desk has one purpose: Skipper once, New session / Open folder / New chat, recent work | P-Desk |
| F8 | Launch choices come before Start: project and machine, then harness, account, flags; a stable action row | P-Launch |

Principles applied everywhere (audit "Across the product" plus the user's brief):

- Color explains state. Strong accent only for the primary action or a small selection cue.
  Violet = Atlas, teal = Dry Docks, amber = a real wait, red = error. Color is always paired with
  a label or glyph.
- Navigation levels are distinct: the project mode has a quiet fill, the active tab an underline,
  keyboard focus its own ring. Each icon has one meaning, and icon-only controls are named.
- Text stays readable under pressure: one heading per surface, normal-weight labels, quieter
  supporting text, aligned baselines and counts. Paths are shortened in the middle, with the full
  value on focus and hover.
- Changes feel local: immediate pressed state; update the affected row; keep the last good list
  while refreshing; distinguish no matches / loading / failed; keep scroll and focus; respect
  reduced motion.
- No dead ends: no enabled control that only announces it isn't available, and no placeholder data.
  Agreed Mac-only actions stay visible with the reason and host name.
- One state vocabulary: Working, Waiting for you, Question, Approval, Error, Blocked, Ready, Idle,
  Stopped, Offline. Process state and activity are separate. Unknown stays unknown.

### Phases

- **P0 Baseline (parallel):**
  - capture harness and "before" matrix (native scenes with `shot`; desktop web and phone through
    headless Chrome with emulation; populated fixtures with long names, many sessions, machines,
    agents, narrow windows and large text; four themes × light/dark);
  - the inventory ledger `docs/programmable-ide/POLISH-LEDGER.md` (every component × native / web
    / phone × inspected, improved and verified);
  - `docs/programmable-ide/DESIGN-STANDARD.md`: tokens, type, spacing and radius scales,
    elevation, state vocabulary, icon meanings, copy rules and interaction states.
- **P1 Foundation (one lane, before screens):**
  - semantic tokens in all four themes, light and dark;
  - renderer states in native and web (hover, pressed, focus ring, selected, disabled,
    elevation, reduced motion);
  - a shared Lua kit available to bundled components and user mods through the public UI API
    (buttons by intent, list rows, section headers, key-value rows, status pills, fields with
    inline errors, empty, loading and error states, menus, toolbars);
  - removal of the ad-hoc styling it replaces.
- **P2 Screens (up to six parallel lanes, each owns files):**
  - P-Desk: Bridge, sidebar, location, work tabs, tab strip, welcome, deck, notifications,
    update bar.
  - P-Inspector: inspector, the phone inspector (TS), session actions, crew, handoff.
  - P-Settings: every Settings section, instructions, skills, crew settings, accounts, machines,
    usage, setup.
  - P-Launch: picker, palette, projects, chats, project search, answer, templates, Dry Dock
    create and reopen.
  - P-Pages: jobs, job sheet, tools, tool editor, Dry Docks, Atlas / Ship's Log, fleet, edit UI,
    agent access.
  - P-IDE: ide, changes, the tab strip in the IDE, Inspect UI overlay, menus and context menus.

  Each lane applies the standard, fixes the audit findings it owns, covers compact and phone, and
  records before and after shots and ledger rows.
- **P3 Verification:**
  - the full "after" matrix;
  - keyboard, focus, accessibility and touch checks;
  - latency and redraw checks (no layout shift, no flicker);
  - two independent design reviews (different providers) and one engineering review; their
    findings are fixed (at most two rounds, then a simplifier);
  - the final visual report and the phone checklist.

Inspect UI option 2 (Deckhand's web client in a Deckhand tab) follows P2, in this release.

## Acceptance (end to end)

1. Unit, Lua and web suites are green.
2. All 64 scenes are green (no `paid` tier).
3. The visual parity set shows native, desktop web and phone next to the references.
3a. Wave 4: every ledger row is verified on native, web and phone; both design reviews are resolved;
    the final report and the phone checklist are delivered.
4. Latency table, optimized build against v0.25.0.
5. GUIDE, UI-API, LEDGER and PROTOCOL are updated.
6. Cross-provider reviews are resolved; at most 2 rounds per lane, then a simplifier.
7. `feat/programmable-ide` is updated locally. Nothing is pushed or merged into `main` without the
   user's go-ahead.
