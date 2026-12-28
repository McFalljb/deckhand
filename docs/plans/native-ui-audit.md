# Native UI audit

Baseline: `512d81275` (after Jobs). [The 80 numbered findings](native-ui-findings.md) record the original problems, not the current UI. The implementation pass is complete. Installation of the native changes and hands-on verification are separate.

## Implementation disposition

Each baseline row occurs once below. The 23 rows with P1 findings and 20 with P2 findings overlap in five places. “Addressed” means a code change with targeted evidence, not that every interaction has passed on a Mac.

| Disposition | Baseline rows |
| --- | --- |
| Addressed priority findings (38) | 01, 04, 07, 09, 13, 16, 17, 21, 22, 24, 27, 29, 30, 33, 35, 37, 39, 40, 44, 46, 47, 48, 49, 50, 52, 53, 54, 55, 59, 60, 61, 62, 68, 69, 75, 76, 77, 78 |
| Additional fixes from follow-up checks and the Jobs redesign (13) | 02, 08, 14, 20, 25, 56, 57, 58, 65, 71, 73, 74, 79 |
| Retain current behavior; no additional change justified by the review (29) | 03, 05, 06, 10, 11, 12, 15, 18, 19, 23, 26, 28, 31, 32, 34, 36, 38, 41, 42, 43, 45, 51, 63, 64, 66, 67, 70, 72, 80 |

The individual boxes below are the **full interaction checklist**. Check one only after comparing all listed states, checking the keyboard path and verifying any change. “Source” and “Pair” describe the initial inventory. In particular, retain explicit session close decisions (12), distinguish Usage from unreported data (28), and keep Merge and Rebase separate (66). Physical Enter, scrolling and focus behavior still need hands-on checks.

## Follow-up verification

These are specific fixes, **not** sign-off on every variant of the corresponding row. Paths below are relative to the [evidence root](native-ui-findings.md#evidence-and-limits). The baseline findings and early test counts are historical. The final branch keeps the existing defaults suite, not the extra per-panel tests used during development. Use screenshots for editable layouts and automated checks for lint, the shared kit and host safety.

| Rows | Change | Evidence and remaining checks |
| --- | --- | --- |
| 04, 22, 24, 29–30 | `e2ce35d84` · independent Show more in Search and saved Projects history; confirm before losing machine or dock drafts | `fix1/` light and dark before/after. Visual fixtures used two-row pages to bring the buttons into view; handler tests use production limits (31st and 9th results), cancellation, discard and late responses. 227 focused tests passed. Physical focus return remains manual. |
| 76 | `e4fbf59b2` · wrap browser requests above their controls | `host/` vs `fix2/` at 320 and 900px, plus 260px after. Automated geometry and clicks checked prompt, permission and download; 68 browser tests passed. Fake engine only, not installed. Toolbar overflow (75) is separate. |
| 35, 39, 49 | Keep notification and permission labels visible; show the selected grant agent and project together; move the empty replacement warning ahead of the editor | `fix3/` before/after, `fix3-installed/` isolated renders with the installed binary. 137 Settings tests passed at this stage. See the Settings follow-up below for history and update offers. |
| 01, 08–09, 13, 16–17, 27, 30 | `fb5e9f283`, `c9ecd7e10` · fit Message above its footer, keep replies with the right shell, name the number dropped, separate dock identity from actions, guard rename while saving | `final-dialogs/` before/after, including held messages and short windows. Delivery, connection and update states were simulated. |
| 52–55, 59–61, 78 | `bdf350b3d` · compact pages with selection and Back, visible service failures, explicit Inbox rejection, scope and destination labels, gallery examples | `final-atlas/`, `final-manage/`. Compare Inbox confirmation, partial undo, paused mods and service review. No service or mod was changed. |
| 21, 31–51, 62, 65 | `6d979fc78` · reachable categories, Undo history and release actions; inheritance, recall, mod confirmations; Add by path selects the folder before launch; IDE follows measured width | `final-settings/`, `final-workspace/`, including 640×480 confirmations. Mod checks use the latest visible snapshot, not an atomic core revision. New Session and IDE require bundled code; real Git, launches and keyboard traversal remain manual. |
| 56–58 | `713deda24` · edit the selected job in place, keep Runs accessible, collapse settings and steps, preserve drafts on a job switch or compact Back | `native/jobsfinal/` vs `native/inplace3/`, `native/inplace-final/` (four themes × light/dark), `native/inplace-installed/` (isolated installed binary), `native/inplace-review/` (post-review). No jobs run. Physical keyboard focus across tabs, horizontal scrolling and live save races remain manual. |
| 68–69, 71, 73–77, 79 | `f005e0006` · distinguish Close Window from stopping sessions, align the prompt caret, retain invalid line input, show image loading and comment targets, improve Find, jump-down, menu semantics and narrow browser controls | `final-host/`, `final-browser/compare-{toolbar,requests}.png`. 89 shared kit checks and 30 targeted host checks passed locally. Fake browser engine; no VoiceOver, real page or OS handoff claim. |
| 01, 06, 21, 25 | `d4c87445c` · restore pi’s three-colour artwork in native icons, menus and buttons without tinting other symbols | `native/logo-before/`, `native/logo-after/`, `native/logo-final/`, `native/pi-eight.png`. All three original fills measured in the Bridge, tab strip and project button across eight appearances. Compiled only. |
| 14, 20, 25, 79 | `7c242b408` · wrap handoff destinations, move Modified beside file counts, keep the fold button beside long mod titles, show Unread separately from Waiting, place Setup output and failures first | `close-inspect/{before,after,pane-before,pane-after}`. Synthetic terminal slot, no real installation. Long pane title used synthetic metadata, not a running mod. The section header fix is native. |
| 02, 07, 35, 37, 46, 54, 56–58, 59, 61, 78 | `7ffe187bc` · omit Continue for missing transcripts, name Work menus, align Notifications labels, explain unavailable accounts and Workspace requirements, correct timeline plurals, bound divider travel and prevent gallery count overlap | `close-work/`, `close-settings/`, `close-manage/`, `close-width/`. Maximum divider positions were simulated, not physically dragged. The shared splitter remains pointer-operated; Settings also provides Inspector width and layout reset. |
| 56–58 | `f4a4d3dcf` · use the wide Jobs page for step previews and editing, with schedule and runs to the right | `wide-jobs/{before,v1,verify-installed}/`, including 2287×990 and narrow fallback. Synthetic data only. |
| 62–65 | `961af694b` · close the IDE drawer on leaving its workspace without undoing pending navigation | `ide-follow/race-{before,after}.txt`, intercepted transitions, not live session changes. |
| 01 | `10223a983` · integrate native macOS buttons and restore the native pi logo in the window | `header/live/` shows actual AppKit controls and the logo after the local 0.32.3 replacement. This build still used the wider rail and a logo-only drag target. |
| 01, 14, 62 | Keep the title and controls together over a 48-point rail, put New and Atlas below it and continue the gradient down each sidebar | `header/window/`, `header/window-rail/`, `header/eight/`, `header/gradient-{dark,light}.png`. The logo stayed at (76, 10) in all 24 expanded, collapsed and narrow IDE renders. These are isolated renders with the AppKit region reserved. Host checks cover press routing, fullscreen, rejected edits and custom headers. Physical dragging, double-click preferences and keyboard traversal still need a Mac check. |

**Title bar follow-up:** `header/live-a6/` and `header/live-54ac/` show the fixed controls and then the center divider meeting the right sidebar at y=44 in the running window. `header/tint-rail/` and `header/corner/` are isolated renders of the subsequent collapsed left divider and continuous title gradient, not installed-window evidence. `header/release-{before,after}/` shows the squeezed IDE navigation at 640 points.

**Installation:** `10223a983` used the signed 0.32.3 core already serving the sessions. The temporary pi artwork override was replaced with the matching native sidebar. Install header changes and their matching panel dependencies together: older overrides deliberately trigger a separate safe strip. IDE and overlay implementations stay bundled-only.

## How to read the inventory

- **Pair**: reviewed the visible viewport at 640×560 light and 1100×760 dark in isolated GPUI. The key in parentheses names the two captures, `<key>-light.png` and `<key>-dark.png`, in the local `native/census` evidence set. These are **not** controlled comparisons of color alone. For fixes compare the same size, theme and state before and after.
- **Prior**: earlier screenshot evidence in `native/{glow,glowtabs,inspector2,ide2,dialogs2,jobsfinal,jobsnarrow}`. **Live**: running-window evidence, not proof for every state in that row. **Source**: mapped in code; needs a fixture or manual verification. **OS**: the app controls the entry point, not the surface.
- A pair covers the named state, not every follow-up in the row. The isolated renderer has no attached core. Disconnected errors are not evidence of a production outage; they do **not** count as a populated success state. No real jobs, connections, installs, permissions, destructive commands or real agents are needed for this review.
- Across every row: compare empty, populated, pending, error, long names, disabled and active states where applicable. Check minimum and wide layouts, keyboard traversal, visible focus, Enter, Escape, return focus, draft retention, scroll reachability and screen-reader labels. Check light and dark on all four themes for shared changes. Keep a clear distinction between *tested*, *visually inspected* and *installed*.

## Acceptance criteria

Use the [ranked findings](native-ui-findings.md#what-should-change-first) for fix order. These are the original checks plus the priority issues found in the second pass.

| Priority | Finding and evidence | Acceptance condition |
| --- | --- | --- |
| 1 · Consequential actions | Browser permission, download and question bars (75–76), Safety labels (49), empty replacement (39), held messages (13), mod actions (44, 53). | Show full target, action and consequence before confirmation. Check 260/320 px browser panes and 640 px windows. Preserve the protected host and cancel behavior. |
| 1 · Forms | New Session (21), Message (27), Notifications (35). | Typed paths cannot launch on the old project. No field covers explanatory text; every control has a visible event name. Test tab, submit and return. |
| 1 · Draft loss | Machines marks edits dirty, but × calls `host.end` → `fresh` + `dismiss`, unlike Escape. Dry Docks `startFrom` resets drafts and `select` can release a partly completed addition. `modals/{machines,main}.js`, `dry_dock/main.js`. | Close, switch and replace must preserve input until an explicit discard. Keep editing must resume the original draft. Test cancellation and success separately. |
| 1 · Page layout | `inbox`, `memory`, `log`, `services`, `mods`: the Bridge leaves ~366 px. Inbox's 280 px rail crushes words into fragments. The other four leave a narrow sliver for detail; Mods counts cover its actions. | Use **measured work area**, not window or requested column size. Show one pane at a time when both won't fit. Preserve selection, search and draft. All actions and a return path must fit. Compare Jobs at 640×480. |
| 1 · Navigation | `safety.3` clips Undo history, `project_tools` loses the last categories, `idebranch` shows Search clipped behind the modal even at a requested 300 px. | Reach every destination without guessing or scrolling an unmarked strip. Keep names/counts, selection and shortcut semantics. |
| 1 · Results | Unified Search counts every match but slices each group at 30 without the Bridge's Show more. `sidebar/main.js::searchDialog`. | Result 31 is reachable in every group and saved session 9 in Projects; changing query resets the limit, first-result Enter still works. |
| 2 · Scope and copy | `alerts.2` version collapses to “…”. `instructions` inheritance diagram loses labels. `sessions` descriptions and `web` helper text truncate. `handoff` note prompt cuts off. | Wrap explanations, not critical controls. Keep version, inheritance, selected scope and next step legible. |
| 2 · Routing | `atlas/inbox.js` “Open in Mods” goes to Settings → Mods. `atlas/memory.js` describes conversations and notes even when limited to skills/timelines. | Label the actual destination and selected scope. Verify navigation and zero/one/many results. |
| 2 · Interaction parity to investigate | New session focuses Title for kinds without Title; verify Enter when adding a path. Compare mod disable/revert and dropping held messages across entry points **including core confirmations**. Compare Prompt recall with learning off. | Establish intended behavior before changing commands, defaults, permissions or confirmation policy. |
| 2 · Native-only | Browser and terminal Find arrows vs editor at zero matches, long origin text in browser prompts, blank image loading, silent invalid Go to line, context menu checked/disabled semantics, keyboard access to splitters/jump-down. | Verify with host fixtures and VoiceOver before calling these resolved. No safety prompt or trusted surface should be replaced by user JS. |

## Window and work area

Source: `window/defaults/panels/{sidebar,work,inspector,status_bar,update_bar}`. Compare a session's status and available actions across Bridge, Fleet, Search, Inspector and the tab bar.

- [ ] **Live + prior** — Bridge expanded/collapsed, short window, compact session density, agent missing, attention, pinned/hidden sessions, multi-machine groups. Preserve the colored icons and origin badge.
- [ ] **Source** — Bridge New menu, per-section filters/sorts/folding, open vs saved session menus, pin/move/hide/resume, recent folders and project/worktree submenu, machine menu.
- [ ] **Source** — Session info loading/error/details, Copy/Send; name, project, folder, machine and remote page prompts. Compare Rename with the work header.
- [ ] **Pair (unified)** — Unified Search All/Open/Projects/Saved/Chats, filter chips, Commands and In files. Exercise >30 entries, no results and keyboard selection.
- [ ] **Source** — Deck view with no current session: welcome vs Needs you/Working/Other groups; pin, focus and close.
- [ ] **Live + prior** — Work toolbar, project picker, session tabs, mod tabs, long titles, preview/pin/dirty/mute/unread; split, zoom, drop, empty and unavailable panes. Test the physical tab boundary, not just text width.
- [ ] **Pair (sessionmenu, tabmenu)** — Session actions and tab right-click palettes. Compare pane ⋯, new-tab and project palettes, disabled moves and remote restrictions.
- [ ] **Pair (rename)** — Rename session with the current title, unchanged/empty/invalid, collision and pending save.
- [ ] **Pair (handoff)** — Hand off sheet: local note, no recipient, remote conversation transfer. A side sheet here is intentional.
- [ ] **Pair (appform)** — New app tab: declared apps vs command, missing/filter/loading. No commands run.
- [ ] **Pair (fileform, mdform)** — Open in editor vs Markdown prompts. Keep identical path semantics, validation and footer order.
- [ ] **Pair (comments)** — Unsent tab comments: Send and close vs Drop. Check closing a whole session, editing, redaction and resolved comments separately.
- [ ] **Source** — Work notices: viewer/take back, offline/login, recovery, exited agent/restart/model, reload/update, held messages and peer approvals.
- [ ] **Live + prior** — Inspector header, closed rail, notifications, active/idle/offline, Todo totals, long labels, worker hierarchy, background shells and context meter. Check document tools, Dry Dock warnings, remote targets and mod sections.
- [ ] **Pair (askanswer) + prior** — Action item inline vs Answer dialog: single, multi, note, queued edit, free text, fallback, length limit, gone/read-only.
- [ ] **Source** — Inspector worker/shell detail: nested drill-down, output, send composer and vanished row.
- [ ] **Live + prior** — Bottom connection status and top update bar: hidden/connecting/retrying/offline/viewed elsewhere/holder lost. Check download, failure, blocked install, restart, harness and Atlas warnings.

## Navigation and dialogs

Source: `panels/{overlays,modals,dry_dock}`. Search/browse dialogs intentionally put actions in the header; submit forms use a footer. Both must close only the top layer and preserve the workspace.

- [ ] **Pair (palette)** — Command palette; machine-specific actions, destructive confirmation for batch actions, long shortcut labels.
- [ ] **Pair (quick, folder)** — Quick Open vs Open in IDE: files, sessions, recent folders, symbols, line/column, open aside, no matches and Browse. **Source** — held recent-tab switcher.
- [ ] **Pair (welcome)** — Setup agents and folders. Check missing/update/sign-in, embedded install output and finish/failure with fakes only.
- [ ] **Pair (new)** — New session: project selection, Add by path, agent title/prompt, Antigravity, shell, browser address, no project and dirty cancel.
- [ ] **Pair (projects)** — Project picker, pinned/remote, worktrees, session lists, agent shortcuts. Check add, rename, remove, missing and pagination.
- [ ] **Pair (chat)** — Chats empty/search. Check explicit-agent start, open/saved, hide, rename, missing and pagination.
- [ ] **Pair (machines, machineadd) + prior** — Machines loading, online/offline, first/additional SSH forms. Check off/kept, validation, cancel, retry, login, rename, remove and open page.
- [ ] **Pair (fleet)** — Fleet across attention, waiting, error, working and idle. Compare unseen vs finished badges; check jump, read and machine filters.
- [ ] **Pair (notifications) + prior** — Loading and populated notifications, unread, clear, destination, pagination, queued/held and approval actions.
- [ ] **Pair (message)** — Message composer. Check recipient picker, switch recipient, draft, sending, held, refusal, gone and ⌘Return.
- [ ] **Pair (usage)** — Usage periods, refreshing and failed providers. Check reported spend, limits, models, resets, stale and empty.
- [ ] **Pair (dry)** — New Dry Dock: search, name, description, folder chooser and disabled submit. Keep distinct green treatment. Check Clone/Worktree/Copy/Symlink, aliases, branch, live-write warnings.
- [ ] **Source** — Dry Dock templates, save/use/delete, existing dock actions, duplicate, add folder, reveal, changes, unlink/discard, stop and dirty confirmation.

## Global and project settings

Source: `panels/settings/{main,model,parts}` and the matching page module. **Global** starts from bottom left; **project** starts from the project toolbar. Preserve inherited vs overridden values and the return destination.

- [ ] **Prior + pair (appearance)** — Appearance, theme picker, system mode, text scale, terminal size, motion and dimming. Search jump may promote a matching row.
- [ ] **Pair (layout)** — Inspector and layout width/reset, UI folder, Problems, gallery, emergency reset and performance details.
- [ ] **Pair (sessions)** — Sessions & Files: main folder, subfolders, global config, previous path, chooser/create, rescan, repair and setup.
- [ ] **Pair (editor)** — Editor saving, trim/newline, wrapping, indentation, invalid settings file and overrides.
- [ ] **Pair (alerts, alerts.1, alerts.2)** — Notification matrix, shortcuts and updates. Check sound picker, reset, signed build, update phases and disabled actions.
- [ ] **Pair (harnesses.pi, harnesses.claude, harnesses.codex, harnesses.agy, harnesses.copilot)** — Each harness page. Check missing/outdated, model/effort, flags, sign-in, restart and project exceptions.
- [ ] **Source** — Add/rename/remove account, profile/method, default and missing accounts, project picker, release dependencies.
- [ ] **Pair (harnesses.rules)** — Setup rules list; pending/review/create/from template, reject, remove.
- [ ] **Pair (instructions)** — Shared → harness → project precedence, inherit/append/replace, preview conflicts, writing, undo, native adoption and archive choices.
- [ ] **Pair (library)** — Tool Library disconnected; by tool vs project, query, folders, pagination, rationale, assignments, managed-only, defaults and overrides need populated evidence.
- [ ] **Pair (tools)** — Skills & prompts: new/edit/share, verify/trust, adoption conflicts, archive/restore/purge, backups.
- [ ] **Pair (tools.1, tools.2)** — MCP servers and Extensions & plugins: filter, config and copy actions, switches, installed and missing.
- [ ] **Pair (tools.3)** — Subagents: profiles, built-in/custom, template, editor, model, copy/import, archive/restore and reset.
- [ ] **Pair (tools.4)** — Mods settings: pause, reload, check, restart without mods, open detail, revert and disable.
- [ ] **Pair (tools.5)** — Project setups: choose project, save/edit, preview/apply Live vs Pinned, blocked and missing, unlink/sync.
- [ ] **Pair (project)** — Project Settings: identity, agent starts, overrides, configuration file creation, linked memory, missing project.
- [ ] **Pair (project_tools)** — Project Tools: Skills, Subagents, Prompts, Extensions, MCP servers and Plugins, counts and search. Verify project vs Chats vs Dry Dock.
- [ ] **Pair (atlas, atlas.1, atlas.2)** — Atlas identity/model/prompt, learning/recall/retention, Jobs limits and pause. Compare corresponding pages.
- [ ] **Pair (safety, safety.1, safety.2, safety.3)** — Permissions, Confirmations, Agent access and Undo history. Verify mixed dials, caller variants, grant/narrow/revoke, grouped undo with synthetic state only.
- [ ] **Pair (web, web.1)** — Web access, address and Machines. Check pairing/countdown/expired, device revocation and failure with synthetic state only.
- [ ] **Source** — Settings search/no matches, held forms, folder/checkbox/select/Markdown forms, unsaved and danger confirmations across all pages.

## Atlas, Jobs, Services and Mods

- [ ] **Source** — Atlas chat is a Home terminal, not a separate Inbox. Compare bar position, Back and Inspect UI across all Atlas tabs.
- [ ] **Pair (inbox)** — Proposals and status rail. Check expanded diff, conflict, review/trust/ignore, setup rules, mod links and undo.
- [ ] **Pair (memory)** — About, note list, filters. Check add/edit, pin/archive, stale, search kinds, partial results, read around, timeline scope/zoom/forget.
- [ ] **Pair (log)** — Activity & Audit empty. Check changes, dismissals, adoptions, filters, Compare tools, Check files, undo one and undo since confirmation.
- [ ] **Prior (jobsfinal)** — Jobs list, attention overview, owner/activity filters, remote, disabled, paused, progress, no jobs. Check missing folder and broken/duplicate notes.
- [ ] **Prior (jobsfinal, jobsnarrow)** — Runs live, loading, failed, output before history. Check deep history, truncation, step results and session/report links.
- [ ] **Prior (jobsfinal)** — New job vs inline edit, compact steps/settings, four step kinds, schedule and limits, folder, errors, owner change and discard. Check stale and in-flight conflicts. Delete is a protected host prompt.
- [ ] **Pair (services)** — Failed and running service list. Check all lifecycle/health badges, denied actions, changed config, logs, follow, truncation and errors.
- [ ] **Pair (servicesnew, servicesdelete)** — New TOML and delete confirmation. Check changed definition review, unsaved cancel and errors. No services started.
- [ ] **Pair (mods)** — Loaded, pending, disabled, quarantined list and detail. Check archived, paused, hashes, capability changes, contributed panes, errors, reject/disable/revert prompts. Approvals belong to the host.

## IDE and host surfaces

- [ ] **Prior (ide2)** — Explorer, Changes, History, Search at 200/300px. Check actual width under squeeze, outline, tree, stage counts, commit and long names.
- [ ] **Source** — Explorer context menus, blank/multi-select, inline create/rename, drag/drop, ignored, follow, undo/redo and compare.
- [ ] **Pair (ideclash)** — File clash Keep all/Replace/Skip; check one, multiple and separate unsaved Save and move/rename.
- [ ] **Source** — Search/replace options, include/exclude, regex errors, match exclusions, progress/cancel, stale/partial results, undo; History commit, merge, per-file and diff return.
- [ ] **Pair (idebranch)** — New branch; check branches/checkouts palettes, start point, merged delete, Git actions, progress, conflict, abort, busy agent, diverged, sign-in and unsaved refusal forms.
- [ ] **Source · `window/src/{app,host,surfaces}.rs`** — Startup, resize, column reset, inactive pane, dropped files, unmounted slots, panel errors, missing tabs and toasts (About, reload, copy, undo, sticky error).
- [ ] **Source · `src/protected.rs`** — Caller-specific confirmations, mod review, capability refusal, searchable picker and text/IME prompt; queue, delayed arming, focus and scroll. Preserve provenance and emergency reset.
- [ ] **Source · `src/protected.rs`** — First close, keep/stop sessions, unsaved file/job, quit/update, core mismatch, holder, rollback. **Live + prior** — override badges, compatibility refusal.
- [ ] **Source · `src/inspect.rs`** — Inspect UI toolbar, navigate, hover, region, annotate, edit/delete, send, destination, remote restrictions and Escape order.
- [ ] **Source · `crates/deckhand-editor`** — Code toolbar, breadcrumbs, More and text menus, editor status, multicaret, goto, save/conflict/recovery, find/replace and errors.
- [ ] **Source · editor** — Gutter peek, blame, split/unified diff, folding, stage/revert/discard, missing/binary/withheld and comparison views.
- [ ] **Source · editor** — Markdown preview, links, image fallback; image loading/error/fit/zoom/pan.
- [ ] **Source · `crates/deckhand-terminal`, `src/term_find.rs`** — Local/remote/agent/setup terminal, cursor, selection, composition, links and menus, jump-down, find and stream states.
- [ ] **Source · `crates/deckhand-browser`** — Navigation, restore, address, zoom, Find, More/page menus, attribution, takeover/stop/hand back, unsupported/failed/crash.
- [ ] **Source · browser** — JS dialogs, leave/reload, permissions, upload/download, blocked popup, progress, annotation, markers and tooltips. CEF owns third-party page content.
- [ ] **Source · `crates/deckhand-app-tab`** — App starting, running, stale, crashed, Wait/Log/Restart, box inspection, hover and comment composer. Guest content is external.
- [ ] **Prior · `panels/kit_gallery`** — Foundations, controls, data and shells. **Source** — specimen modal, sheet, held dialog/list, tree menu, delete and palette. Compare against real flows, not just specimens.
- [ ] **Source · `crates/deckhand-kit`** — Dropdowns, contextual menus, tooltips, inline edit, resize/drag affordance and focus trap. Check VoiceOver states and keyboard-only use.
- [ ] **OS · `window/src/{menubar,os,host}.rs`** — Deckhand, File, Edit, View, Session, Window and Help; enabled/checked state, submenus, shortcuts, title bar, Dock, notification reply, system chooser, Finder and external links.
