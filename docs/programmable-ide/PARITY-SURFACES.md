# Parity audit B: surfaces, overlays, panels, web and phone

This is a read-only audit with static reading only. Nothing was built, launched or run. Branch `feat/ux-parity-surfaces`, HEAD `09a2fe79`.

**Legacy baseline.** The baseline is `643a9c1d`, which is `origin/main` and v0.25.0 per [W00-INVENTORY.md](W00-INVENTORY.md). The local `main` ref in this clone is stale (#424), so every legacy citation is `git show 643a9c1d:src/<file>`.

**Targets** are the W00 dispositions (same / adapted / desktop-only / platform-only), START-HERE.md, Web-and-Phone.md, and the rendered demo refs in `/tmp/dh-preview/refs/*.png`. Current renders in `/tmp/dh-preview/*.png` (`desk-r3`, `r2-atlas`, `r3-09_new_session`, `jobtest`, `polish_web_*`) come from other sessions. Their exact commit is unknown, so any polish note that depends on them says so.

## Legend

**Path prefixes:**
- `C/` = `ui/deckhand/components/`
- `R/` = `ui/deckhand/root.lua`
- `W/` = `web/src/uitree/`
- `A/` = `web/src/app/`
- `L:` = `643a9c1d:src/` (legacy)
- `L:web/` = `643a9c1d:web/src/app/` (the legacy Preact client)

**Statuses** (used in every column):

| Status | Meaning |
|---|---|
| **OK** | Present and equivalent, or an agreed adaptation |
| **PARTIAL** | Present, but sub-features or entry points are missing |
| **MISSING** | No control or surface |
| **BROKEN** | A control or setting exists but cannot work as shown |
| **N/A-retired** | Retired by #619–#621 or earlier; do not revive |
| **N/A-platform** | Only in the Web and Phone columns: the W00 disposition is platform-only or desktop-only. An exception still needs agreement (Web-and-Phone.md) |

**Markers:**
- A trailing `?` means **UNVERIFIED**: static reading can't decide it.
- **†** means the web/phone path runs through a Lua `ui.intent` that calls `deck.actions.dispatch`, so it is affected by finding **X1**.

**The Status column** is derived from the Mac, Web and Phone cells by the rule under Summary counts, ignoring N/A cells and ignoring X1. X1 is reported once, as its own row, so it does not turn every web row BROKEN.

**Scope.** Settings coverage here stops at the shell and page level. Row-by-row coverage of the 77 registry rows is not in this audit.

## Summary counts

There are **156 feature rows** across the per-surface tables in §2–§12. Counts by the Status column, where `?` means UNVERIFIED:

| Status | Rows |
|---|---|
| OK | 83 (3 of them OK?) |
| PARTIAL | 60 (3 of them PARTIAL?) |
| MISSING | 7 |
| BROKEN | 3 (1 of them BROKEN?) |
| N/A-retired | 3 |

14 rows carry an UNVERIFIED (`?`) status or cell. Six cross-cutting findings (X1–X6, §1) sit outside these counts. Two of them, X1 and X2, are BROKEN? and could change most Web and Phone cells.

**How Status is derived** (mechanically, from the three platform cells, ignoring N/A cells and X1):
- OK: every applicable cell is OK.
- BROKEN: any applicable cell is BROKEN.
- MISSING: missing on the Mac, or on every applicable platform.
- PARTIAL: otherwise.

This is why a row missing only on the phone shows PARTIAL. Section 14 ranks the gaps by importance instead.

Per-platform cells (156 rows each):

| Column | OK | PARTIAL | MISSING | BROKEN | N/A-platform / N/A | — (retired) |
|---|---|---|---|---|---|---|
| Mac (Lua + native surfaces) | 96 | 37 | 5 | 2 | 13 (web or phone-only flows) | 3 |
| Web (desktop browser) | 73 | 35 | 15 | 2 | 28 | 3 |
| Phone (compact) | 71 | 26 | 25 | 1 | 30 | 3 |

Read the Web and Phone columns together with X1/X2. If X1 holds, every cell marked † is effectively BROKEN.

## 1. Cross-cutting findings (read first)

| # | Finding | Evidence | Status | Fix note |
|---|---|---|---|---|
| X1 | **Lua intents on web and phone may never reach the core.** A web click on a `ui.intent` goes out as `ui.event` to the core's headless UI host. The intent's `deck.actions.dispatch` becomes a `ui.effect` line addressed to client `"*"`. The core only relays lines for the subscribed browser client, and nothing else reads `"*"`/`ui.effect` (rg over `src/`, `tools/`, `web/src`). If this holds, every † control does nothing on web and phone, including:<br>• Bridge New…, Fleet and Bell<br>• palette run<br>• picker Start / select project<br>• sidebar row menu, sort, view and rename<br>• Changes file select<br>Plain `deck.act` buttons are unaffected. | `W/store.ts:1475-1481`; `src/uilua/host.odin:1031-1045`; `src/uilua/headless.odin:109-115` (emit `"*"`); `src/core/ui_supervisor.odin:547-551` (relay filter). The web store handles only `ui.full`/`ui.patch`/`ui.reset` (`W/store.ts:1250-1252`) | **BROKEN?** | Route host `ui.effect` `deck.actions.dispatch` into the core as a command with the browser's caller (UI provenance) in `ui_supervisor_read`. Add a headless round-trip test: click intent → command observed. |
| X2 | **Native-only actions are shown on web.** Buttons whose action is `{kind="native"}` reach the headless host, which has no window. Web examples:<br>• Changes file select (`changes_select`) and Open (`changes_open_hunk`)<br>• IDE Refresh and pages<br>• Setup Check again and Copy<br>• the Inspector's "proposals in Inbox →" | `C/changes.lua:110,125`; `C/ide.lua:152,166,267,274-277,299,319`; `C/setup.lua:58,122`; `C/inspector.lua:372` | **BROKEN?** (web) | Gate on `p.web`, or give each one a core command. Changes file selection needs a core-side `changes_select`. |
| X3 | **Context menus are right-click only.** `on_context` maps to DOM `contextmenu` only. There is no long-press handler, and iOS Safari does not fire `contextmenu`. Android Chrome usually does. | `W/Renderer.tsx:618-626`; `rg -i "long.?press" web/src` → none | **MISSING?** (phone) | Add a long-press → context dispatch in the renderer, or give a `…` button on every row that has `on_context`. Affects the picker project and session menus, the tab menu and the machine menu. |
| X4 | **Legacy mod surface APIs render nothing on Mac and desktop web.** `deck.panel.set`/`mod_panel_set`, `deck.bar.set`/`bar.set` and mod styles are still in the mod API and PROTOCOL. No window or Lua code reads `state.mod_panels`, `mod_bars` or `mod_styles`. Only the phone Inspector shows legacy panels. Shipped examples still call them. | `src/lua_sandbox/mod_vm.odin:40-52`; `docs/PROTOCOL.md:405-408`; `rg -e mod_panels -e mod_bars -e mod_styles src/*.odin` → none; `W/inspector.ts:195-226`; `examples/mods/blocked-permission-bell`, `worktree-session` (bar.set per `lua_sandbox_test.odin:416-443`) | **BROKEN** | Either draw them as bundled `inspector.sections` / work-bar extensions, or retire them explicitly: refuse with a message and update PROTOCOL and the examples. |
| X5 | **No type scale in the UI API.** `UiProps` has `weight` but no size. Native enlarges only `role="heading"` with weight bold. Web sizes are per-key CSS selectors. Most page titles are semibold, so they render at body size. | `ui/api.lua:37-80`; `src/ui_tree.odin:987-988`; `W/uitree.css:199-262` (e.g. `.uit-w-4[role=heading]` at 262); `C/jobs.lua:269` ("All jobs" is semibold) | PARTIAL | Add a `size`/`variant` token (`title`, `heading`, `label`, `caption`) read by both renderers. Then retire the key-specific CSS. |
| X6 | **Motion is absent.** No bundled component sets `motion`, and legacy pane glide, dim and row flash were deleted with `ui_pane_motion.odin`. | `rg "motion\s*=" C/*.lua` → none; `L:ui_pane_motion.odin:8,109,117` | PARTIAL | Selection, hover and open transitions per the Study 06 timings. Honour `reduce_motion` (`src/ui_tree.odin:1016`). |

## 2. Shell, navigation and the Bridge header (W00 §3.1)

| Feature | Legacy | Mac Lua | Web | Phone | Status | Fix note |
|---|---|---|---|---|---|---|
| Root layout: left, centre, right rails; ⌘B / ⌥⌘B | `L:ui.odin:876-895`; `L:ui_sidebar.odin:59-140` | OK `R/:123-160` | OK `W/Renderer.tsx:294-370` (local ratio) | OK single column `R/:225-240` | OK | — |
| Rail resize, double-click reset, minimum widths | `L:ui_sidebar.odin:105-140` | OK `R/:145-150,190-200` | OK (localStorage per split) | N/A-platform | OK | — |
| Top bar: brand, global search pill, fleet summary, toolbar buttons | `L:ui_toolbar.odin:25-60` | PARTIAL: no top bar; Fleet and Bell icons in the Bridge header `C/bridge.lua:48-58`; Search, Usage, Deck and New Dry Dock only in the right-click menu on New… `C/bridge.lua:82,88-94` | PARTIAL (same; browser ⌘K may be reserved and there is no visible Search) | OK drawer `C/bridge.lua:19-34,97-108` | PARTIAL | Add a visible Search pill/button on desktop (Study 06 shows "Jump to a session, file or command ⌘K") and visible Deck/Usage/New Dry Dock items. |
| Attention counts and Next | `L:ui_fleet.odin`; `L:ui_toolbar.odin:57` | OK `C/bridge.lua:6-17,74-77` | OK | OK `C/bridge.lua:104` | OK | — |
| Fleet (machines and needing-you list) | `L:ui_fleet.odin` | OK `C/fleet.lua:44-79` | PARTIAL (Reconnect disabled `C/fleet.lua:37`) | PARTIAL (no Peek `C/fleet.lua:55,77`) | PARTIAL | — |
| Deck view: cards and attention groups | `L:ui_deck.odin:3-45` (summary line, message preview, age, harness and machine chips, tab dots, hover Peek and `…`, ←→↑↓, flash, empty state) | PARTIAL `C/deck.lua:3-36`: Open, Pin and × only; grid key nav; no preview, age, Peek, `…`, machine chip, summary or empty state; Unread folded into Needs you | PARTIAL (regression: legacy web deck had inline Confirm, Send now and Reply `L:web/Deck.tsx:45-90`) | MISSING (legacy phone home: attention-first Deck with inline actions and Findings `L:web/Deck.tsx:1-3,9`) | PARTIAL | Port the card body (message, age, chips) and inline actions through `confirm_pending`, `claude_held` and reply. Make it the phone's home. |
| Peek (read-only look at a waiting tab) | `L:ui_peek.odin:1-35` (⌘↩ Open, ⌥⌘A next, ⇧⌥⌘A previous, Space from the keyboard row, bell eye) | PARTIAL: row-menu Peek dialog has only Done `C/sidebar.lua:313-314,393-395`; Fleet inline Peek `C/fleet.lua:55,77` | PARTIAL (TermMirror `W/Surfaces.tsx:293-301`) | MISSING (Fleet Peek hidden on compact; row menu unreachable, X3) | PARTIAL | Add Open and Next/Previous to the Peek dialog. Add a phone Peek through the Inspector or Fleet. |
| Next / previous needing you; recent; session_1..6 | `L:actions.odin` | OK (native keybindings plus the Bridge Next) | PARTIAL (Next only; no previous or recent control) | PARTIAL (no header swipe; legacy `L:web/Phone.tsx:126-156`) | PARTIAL | Restore the phone header swipe. |
| Tab strip (single strip, close, active, marks) | `L:ui_panes.odin` (strip per pane) | PARTIAL: one strip per session `C/work.lua:304-345`; no per-pane strips | PARTIAL | OK compact strip `C/work.lua:347-363` | PARTIAL | A per-pane strip, or mark which pane each tab is in. |
| Tab drag, reorder and drag into another pane | `L:panes_drag.odin` (deleted) | MISSING (tree drags are tree-item only `src/ui_tree.odin:2222-2300`) | MISSING | N/A-platform | **MISSING** | Add `on_drop` to `ui.tab` plus a native ghost, or keyboard move-left/right actions. |
| Tab right-click menu | `L:ui_panes.odin:240-249` (split right/down, move tab left/right/up/down, Close tab / Close session) | PARTIAL `C/work.lua:77-103` (Split, Move to next pane, Keep, Close, Restart; no directional moves; no Close session on the main tab) | OK (right-click) | MISSING? (X3; Keep/Close in tab tools `C/work.lua:142-151`) | PARTIAL | Add move left/right/up/down rows. |
| New tab menu (+) | `L:ui_sidebar.odin:463-485` (shell, per-account Claude/Codex/Agy rows, "…with flags" rows, Copilot, browser, app, New chat, New session in project, split rows) | PARTIAL `C/work.lua:326-343` (no per-account rows, no "with flags" rows, no New chat) | PARTIAL (app is command-only `C/work.lua:519`; browser opens a platform card) | PARTIAL | PARTIAL | Add account rows from `settings.harnesses[].accounts`, plus flags rows that open the picker request. |
| Reopen closed tab; tab_1..9 | `closed_tabs.odin` (kept) | OK (native actions) | MISSING (palette has no live actions on web) | N/A-platform | PARTIAL | Expose the action table to web (see Palette). |
| Split, zoom and equalize panes | `L:ui_panes.odin` | OK `C/work.lua:442-446`; `C/palette.lua:17-20`; `R/:35-50` | OK | N/A-platform | OK | — |
| Dim inactive panes; focus-line glide | `L:ui_pane_motion.odin:8,109,117` | **BROKEN**: Settings row `dim_panes` (`src/core/settings_registry.odin:151`) toggles `dim_panes_off`, which no window code reads (`rg dim_panes_off src/*.odin` → only `actions.odin:44`) | MISSING | N/A-platform | **BROKEN** | Re-implement the dim in `ui_tree` surfaces, or remove the setting. |
| Toasts and tooltips | `L:toast.odin`, tooltip in `L:ui_toolbar.odin` | OK (`src/toast.odin` kept; `ui.tooltip`) | OK `A/App.tsx:463`; `W/Renderer.tsx:409-437` | OK toasts; tooltips N/A-platform | OK | — |
| macOS menu bar | `L:menubar.odin` | OK (kept natively) | N/A-platform | N/A-platform | OK | — |
| Quit-with-sessions notice | `L:quit_notice.odin` | OK (kept) | N/A-platform | N/A-platform | OK | — |
| Handoff: View here / Take Back / "Viewed in …" | `L:web/App.tsx` | OK `C/handoff.lua:8-26` | OK `W/Host.tsx:77-86` | OK | OK | — |
| Reconnecting pill; Disconnected / Try again | `L:web/App.tsx` | N/A | OK `A/App.tsx:288-293` | OK | OK | — |
| New session on another machine | `L:ui_handoff.odin` (`Menu_Handoff`, project and session menus) | PARTIAL: picker Remote scope `C/picker.lua:72,93-96`; no "New session on <machine>" row in the menus | PARTIAL | PARTIAL | PARTIAL | Add handoff rows to the project and session menus. |
| Continue this conversation elsewhere (pi) | `L:ui_handoff.odin` | PARTIAL: focused tab only `C/work.lua:139-141,154-164`; not from a Bridge row | OK | OK | PARTIAL | Add it to the session row menu. |
| Update bar | `L:ui_update.odin` | OK `C/update_bar.lua:10-36` | OK | OK | OK | — |
| Holder-lost bar | `L:ui_holder.odin` | OK `C/work.lua:428-430` | MISSING (gated `not p.web`; W00: same, status only) | MISSING | PARTIAL | Show a status-only row on web. |
| Empty desk (Welcome) | `L:ui_deck.odin:81-82`; `L:ui_toolbar.odin` Empty_* | OK `C/welcome.lua:2-30` | OK (typed path) | OK | OK | — |
| Agent drawer (⌘J) | already gone at baseline (`L:drawer.odin` is 6 lines) | — | — | — | N/A-retired | — |

## 3. The Bridge session list (navigator) (`L:ui_sidebar.odin`)

| Feature | Legacy | Mac Lua | Web | Phone | Status | Fix note |
|---|---|---|---|---|---|---|
| Open sessions grouped by machine, then dock, project or Chats; Pinned; Recent | `L:ui_sidebar.odin` | OK `C/sidebar.lua:143-207` | OK | OK as a session tab strip `C/sidebar.lua:411-423` | OK | — |
| Projects tree with stored history in the navigator | `L:ui_sidebar.odin:1305` ("No projects yet", drop hint) | OK, moved to the Projects/Start work library (Study 06) `C/projects.lua:39-43` | OK | OK | OK | — |
| Filter field | `L:ui_sidebar.odin:2064` | OK `C/sidebar.lua:388-390` | OK | MISSING (compact has no filter `C/sidebar.lua:411-423`; `C/session_actions.lua:19-34`) | PARTIAL | Add the filter to the compact navigator (Web-and-Phone: "Search and filter"). |
| Quick views: All / Needs you / Working | `L:ui_sidebar.odin:994` (chips) | OK `C/sidebar.lua:210-238` | OK † | PARTIAL (no Working `C/session_actions.lua:22-26`) | PARTIAL | — |
| Attention view, tiered | `L:ui_sidebar.odin:2457-2518` | OK `C/sidebar.lua:146-155` | OK † | OK sort | OK | — |
| Sort menu; group by project; compact rows | `L:ui_sidebar.odin:503-508` | OK `C/sidebar.lua:240-252` | OK † | OK `C/session_actions.lua:35-42` | OK | — |
| Show hidden | `L:ui_sidebar.odin:507` | OK `C/sidebar.lua:231-232` | OK | OK `C/session_actions.lua:29-30` | OK | — |
| Keyboard: ↑↓ from the filter to rows, Enter opens, Space peeks | `L:ui_sidebar.odin:2457-2518` | MISSING (rows are plain buttons; no focus_group nav) | MISSING | N/A-platform | **MISSING** | Wrap the list in `ui.focus_group{nav="vertical"}`. Add filter ↓ → first row, plus Space = Peek. |
| Row decorations: age, status flash, hover Peek and `…` | `L:ui_sidebar.odin:1144,1644` | PARTIAL `C/sidebar.lua:39-64` (meta text and harness icon; no age, flash or hover actions) | PARTIAL | PARTIAL | PARTIAL | Add an age ("3m"), as in Study 06. |
| Project rename (inline) | `L:ui_sidebar.odin:401` | PARTIAL: a form above the list `C/sidebar.lua:347-356`; right-clicking a group header jumps straight to rename `C/sidebar.lua:112` | PARTIAL † | PARTIAL `C/session_actions.lua:58-65` | PARTIAL | A header right-click should open the project menu, not rename. |
| Session rename (Claude title, pi `/name`) | `L:ui_sidebar.odin:436-437` | PARTIAL: Claude only `C/sidebar.lua:316`; `C/picker.lua:274`; pi rename MISSING | PARTIAL | MISSING | PARTIAL | Wire `pi_rename` for open pi sessions. |
| Machine headers, status and menu | `L:ui_sidebar.odin:2404-2425` | OK `C/sidebar.lua:186-199,254-293` | N/A-platform (hidden `p.web`) | N/A-platform | OK | — |
| Session info ⓘ (copy, send to Atlas) | `L:ui_sidebar.odin:413` | OK `C/sidebar.lua:56-59,396-401` | N/A-platform (paths) | N/A-platform | OK | — |
| Add a project: open folder, Finder drop on the Bridge | `L:ui_sidebar.odin:1305` | OK `R/:154-156,176-180`; `C/navigation.lua:15-17` | OK typed path `C/navigation.lua:23-24` † | OK `C/bridge.lua:36-46` † | OK | — |
| Usage section at the foot | `L:ui_usage.odin` | OK, moved to Inspector Usage `C/inspector.lua:392-405` | OK | OK | OK | — |
| Empty state (no sessions) | `L:ui_sidebar.odin:1305` | PARTIAL: only "Nothing matches" while filtered `C/sidebar.lua:405` | PARTIAL | PARTIAL | PARTIAL | Add "No sessions open: New… or open a folder". |

## 4. Projects library / Start work picker (`L:ui_picker.odin`, project tree)

| Feature | Legacy | Mac Lua | Web | Phone | Status | Fix note |
|---|---|---|---|---|---|---|
| Project list: filter, All / Pinned / Remote, count, pages | `L:ui_sidebar.odin` | OK `C/picker.lua:67-108` | OK † | OK | OK | — |
| Pin ★ per row | `L:ui_sidebar.odin:373` | OK `C/picker.lua:92-93` | OK | OK | OK | — |
| Session history per project: open / resume, filter, pages | `L:ui_sidebar.odin` | OK `C/picker.lua:170-233` | OK † | OK | OK | — |
| Start: harness tabs, accounts, presets/templates, flags field | `L:ui_picker.odin`; `L:ui_flags.odin` | OK `C/picker.lua:110-168` | OK † | OK † | OK | — |
| Model picker | `L:ui_picker.odin` (models) | PARTIAL: Atlas only `C/inspector.lua:366-370`; Claude "Restart with model…" `C/work.lua:115-119` | PARTIAL | PARTIAL | PARTIAL | Is there a per-tab model choice for pi/Codex outside the terminal? |
| IDE / Jobs / Tools shortcuts per project | — (new) | OK `C/picker.lua:149-155` | OK † | OK † | OK | — |
| Chats list and New chat | `L:ui_sidebar.odin` (Chats group) | OK `C/chats.lua:5-58` | OK † | OK | OK | — |
| Forget missing projects | `L:ui_sidebar.odin` | OK `C/projects.lua:32` | OK | OK | OK | — |
| Create Dry Dock entry | — (new) | OK `C/projects.lua:23-24` | OK | OK | OK | — |

## 5. Context menus (17 `Menu_Target`s, `L:ui_sidebar.odin:188-206`)

| Target | Legacy items | Mac Lua | Web | Phone | Status | Fix note |
|---|---|---|---|---|---|---|
| `Menu_New_Session` (harness picker) | `L:harness.odin` | OK, picker launch `C/picker.lua:110-168` | OK † | OK † | OK | — |
| `Menu_Project` | `L:ui_sidebar.odin:370-411`: Pin/Unpin, **Move up/down**, New session, with flags, **New session on <machine>**, per-account New Claude/Codex/Agy tab, **…with flags** per harness, Copilot, **New job for this project…**, Rename, Sort sessions, Reveal, Copy path, Hide | PARTIAL `C/picker.lua:250-272` (has Pin, New session, with flags, one row per harness, Rename, Sort, Reveal, Copy path, Hide; lacks the bold items) | PARTIAL (no Reveal/Copy, by design) † | MISSING? (right-click only, X3) | PARTIAL | Add Move up/down, handoff rows, New job (prefilled `job_sheet`) and account/flags rows. |
| `Menu_Session` | `L:ui_sidebar.odin:412-462`: Copy info, Send to, Pin, **Move up/down**, New X tab here (per account), Rename (Claude **and pi**), **New session / Continue on <machine>**, Reveal, Copy path, Peek, Mark unread, Hide, Restart, Close | PARTIAL `C/sidebar.lua:296-345`; `C/picker.lua:273-289` | PARTIAL † | PARTIAL: `C/session_actions.lua:43-56` has only Pin, Hide, Unread, Rename project and Close | PARTIAL | Add Move up/down, pi rename and handoff rows. Bring Peek, Restart and Info to phone. |
| `Menu_Sort` | `L:ui_sidebar.odin:503-508` | OK `C/sidebar.lua:240-252`; `C/picker.lua:241-247` | OK † | OK | OK | — |
| `Menu_New` (tab +) | `L:ui_sidebar.odin:463-485` | PARTIAL (see §2) | PARTIAL | PARTIAL | PARTIAL | — |
| `Menu_Editor` | `L:editor_view.odin` | OK, native `src/pane_chrome.odin:303-330`; `src/editor_view.odin:1249-1260` | N/A-platform (browser textarea menu) | N/A-platform | OK | — |
| `Menu_Files` | `L:ui_files.odin:1279-1343`: Open, **Open in preview**, **Open to the side**, **Open Markdown preview**, New file/folder, Rename (F2), Trash, Reveal, **Copy path**, **Copy relative path**, **Open terminal here**; multi: Copy paths | PARTIAL: an action bar, not a menu, `C/ide.lua:176-235` (Cut, Copy, Duplicate, Reveal, Trash, Rename; multi: Copy paths/relative); lacks the bold single-file items | MISSING (no tree on web, §8) | MISSING | PARTIAL | Add the missing single-file rows. Right-click should open a menu (`C/ide.lua:85` opens the rename op instead). |
| `Menu_Worktree` | `L:ui_worktrees.odin:350-364`: switch, **Open terminal here**, New session here, **Show changes**, **Reveal**, **Copy path**, **Copy branch name**, Clean up… | PARTIAL `C/work.lua:401-425` (switch, New session in, Clean up) | PARTIAL (no cleanup) † | MISSING? (checkout chip only in the desktop address `C/work.lua:377-399`) | PARTIAL | Add the bold rows. Give phone a checkout entry. |
| `Menu_Job` | `L:ui_jobs.odin` | OK, inline row buttons `C/jobs.lua:171-180,213-226` | PARTIAL (Edit note and report hidden `C/jobs.lua:178,222`) | OK | PARTIAL | Web Edit needs the document service (L1). |
| `Menu_Browser` | `L:browser_polish.odin:594-628` | OK (native kept) | N/A-platform | N/A-platform | OK | — |
| `Menu_Term_Link` | `L:term_links.odin:775-803` | OK (native kept `src/term_links.odin:692,775-803`) | OK `A/App.tsx:477` LinkSheet | OK | OK | — |
| `Menu_Machine` | `L:ui_sidebar.odin:2404-2425` | OK `C/sidebar.lua:254-293` | N/A-platform | N/A-platform | OK | — |
| `Menu_Tab` | `L:ui_panes.odin:240-249` | PARTIAL (§2) | OK | MISSING? (X3) | PARTIAL | — |
| `Menu_Handoff` | `L:ui_handoff.odin` | PARTIAL (picker Remote) | PARTIAL | PARTIAL | PARTIAL | — |
| `Menu_Pi_Handoff` | `L:ui_handoff.odin` | OK `C/work.lua:154-164` | OK † | OK † | OK | — |
| `Menu_Panel_Row` | `L:ui_sidebar.odin:509-517`: panel actions, **Copy id** | PARTIAL: actions inline `C/inspector.lua:46-101`; no right-click and no Copy id | N/A-platform (User_Here) | PARTIAL | PARTIAL | Add Copy id to an overflow menu. |
| `Menu_Overflow` (bar `…`) | `L:ui_kit.odin` | OK (bars wrap instead `C/work.lua:220-262`) | OK | OK | OK | — |

## 6. Overlays (14 `Overlay` kinds, `L:ui_bell.odin:435`)

| Overlay | Legacy | Mac Lua | Web | Phone | Status | Fix note |
|---|---|---|---|---|---|---|
| Peek | `L:ui_peek.odin` | PARTIAL (§2) | PARTIAL | MISSING | PARTIAL | — |
| Bell | `L:ui_bell.odin:1-40`: Today/Earlier groups, age, place, Peek eye, keyboard row, Mark all read, Clear | PARTIAL `C/notifications.lua:17-51` (no groups, age or Peek; a Read/Unread badge on every row) | OK + Web Push `A/App.tsx:680` † | OK † | PARTIAL | Add relative age and Today/Earlier groups. |
| Quick settings popover (gear) | `L:ui_toolbar.odin:8-11` | PARTIAL: replaced by the full Settings overlay `R/:181-182` | PARTIAL | PARTIAL | PARTIAL | Agree on the retirement. If not retired, add a small Appearance/Look/Text-size popover. |
| Shortcuts sheet (⌘/) | `L:ui_toolbar.odin:12-13` | OK, Settings › Keyboard & Menus `C/settings.lua:19`; `R/:182` | OK | N/A-platform | OK | — |
| Setup (first run) | `L:ui_setup.odin:1-27`: harness checklist with Install/Update in a terminal, main folder, **Chats folder**, **Claude accounts**, **Antigravity accounts**, **layout tree** | PARTIAL `C/setup.lua:93-140` (folder and checklist with Copy command; none of the bold steps) | OK ("at the Mac" `C/setup.lua:119`) | N/A-platform | PARTIAL | Bring back the Chats folder and multi-account steps, or point to Settings rows. Decide whether Copy replaces Install. |
| Palette (⌘K, ⌘P, `@`, `:`) | `L:palette.odin:23-58`: kinds Action, Tab, Session, Project, File, App, Page, Machine, Folder, Flags, Mod, Problem, Symbol; fuzzy match; recents | PARTIAL `C/palette.lua:35-124` (word substring, one recent; no Tab, Page, Machine, Folder or Problem kinds) | PARTIAL: no live action table on web (`live` false), so only 13 fixed rows `C/palette.lua:10-24` plus quick rows; no files (paths gated `src/core/ui_view.odin:396-398`) † | PARTIAL † | PARTIAL | Project the action table to web scope (action ids and titles hold no secrets). Add the missing kinds. |
| Menu (engine) | `L:ui_sidebar.odin:208-260` | OK, `ui.menu` plus the native surface menu `src/pane_chrome.odin:301-330` | OK | MISSING? (X3) | PARTIAL? | — |
| Picker (harness/model/account/worktree) | `L:ui_picker.odin` | PARTIAL (§4 model) | PARTIAL | PARTIAL | PARTIAL | — |
| Deck | `L:ui_deck.odin` | PARTIAL (§2) | PARTIAL | MISSING | PARTIAL | — |
| Settings page | `L:ui_settings_page.odin` | OK shell, §10 | OK | OK | OK | — |
| Job sheet | `L:ui_job_sheet.odin:1-35`: Name, Project, live-parsed Schedule, **Model and Thinking**, **Steps editor**, **Access**, **Notify**, **Advanced**, Preview note, Edit as note | PARTIAL `C/job_sheet.lua:19-68` (Name, Schedule, Prompt, Owner, Folder; the rest via "Edit note" in the editor `C/jobs.lua:178,222`) | PARTIAL (no Edit note) | PARTIAL (desktop-only per W00) | PARTIAL | Restore the schedule parse preview and the model field at least. |
| Action item answer | `L:ui_action_item.odin:369,441-458` (edit a queued answer, queued count) | PARTIAL `C/answer.lua:3-80` (no editing a queued answer: "Answered: the agent has not taken it yet") | N/A-platform (User_Here, "At your Mac") | N/A-platform (draft only `W/Host.tsx:163`) | PARTIAL | Allow editing a queued answer (`action_item_answer` takes `rev`). |
| Outline | `L:editor_view.odin` outline | OK (native `src/pane_chrome.odin:280-283`; IDE Outline `C/ide.lua:291-330`; palette `@`) | PARTIAL (no outline in the web editor) | N/A-platform | PARTIAL | — |
| Mod prompt (`deck.ui.input`/`pick`) | `L:ui_mod_prompt.odin` | OK (native kept `src/ui_mod_prompt.odin`) | MISSING (no renderer; legacy web never had one either) | MISSING | PARTIAL | Render `mod_prompt` on web. A mod otherwise blocks waiting for an answer while the user is on a browser. |

## 7. Work surfaces (Tab_Kind, W00 §3.2)

| Feature | Legacy | Mac Lua | Web | Phone | Status | Fix note |
|---|---|---|---|---|---|---|
| Terminal tabs (pi, shell, Claude, Codex, Agy, Copilot) | `term_view*.odin` (kept) | OK `R/:17-29` | OK `W/Surfaces.tsx:266-291` | OK `A/Term.tsx:243-500` | OK | — |
| Composer: drafts, `/`, ⇧Tab, Keys, quick replies, Select, Copy, ↓ Newest, pinch | `L:web/Phone.tsx` | N/A (terminal-first; W00 §6 decision still open) | OK | OK `A/Term.tsx:243-500` | OK | — |
| Dead/exited tab: Restart, Restart with model, exit text | `L:ui_dead_tab.odin` | OK `C/work.lua:108-121,246` | OK | OK | OK | — |
| Harness bars: held texts, Claude/pi reload, update, Codex signed out, old version | `L:ui_claude*.odin`, `L:ui_reload.odin` | OK `C/work.lua:123-134,204-276` | OK (copy/settings/dismiss gated `C/work.lua:265`) | OK | OK | — |
| Default flags and per-start flags | `L:ui_flags.odin` | OK `C/picker.lua:157-166`; `C/settings.lua:454-456` | OK (per-start flags; saved defaults at the Mac: they may hold secrets) | N/A-platform | OK | — |
| Editor tab (multicursor, find/replace, go to, syntax, gutter, diff vs HEAD) | `editor_*.odin` (kept) | OK (native surface `C/ide.lua:310-330`) | PARTIAL `W/WebEditor.tsx` (textarea, find, save, undo, syntax, gutter, go to line/symbol; no replace, multicursor or diff vs HEAD) | PARTIAL (the same textarea; W00 says small edits) | PARTIAL | — |
| Image view | `image_view.odin` (kept) | OK | MISSING (platform card `W/Surfaces.tsx:204-213`; W00 target: same) | MISSING | PARTIAL | Serve the image bytes over the link (read-only). |
| Markdown tab (preview / source) | `L:markdown_view.odin` | OK `C/work.lua:146-148` | OK `W/Surfaces.tsx:49-60` | OK | OK | — |
| Changes: list, stage/unstage file, discard, commit, hunk staging | `L:ui_changes.odin:61-69,271,331`; `diff_view.odin:7` | OK `C/changes.lua:13-118` plus the native hunk buttons | PARTIAL/BROKEN? (file select and Open are native, X2; no hunk staging in `W/Surfaces.tsx:258-268`) | PARTIAL (same) | PARTIAL | Make `changes_select` a core command. |
| Branch "→ default · N ahead" header | `L:ui_changes.odin:271` | MISSING (`C/changes.lua:90` shows the branch only) | MISSING | MISSING | **MISSING** | — |
| Comments queue: edit, delete, Send now, ask on close | `L:ui_comments.odin` | OK `C/work.lua:167-202,248-252` | OK | OK; anchored diff note `W/Surfaces.tsx:136-158` | OK | — |
| Browser tab and its native chrome/menu | `browser*.odin` (kept) | OK? (native bar inside the surface; Lua adds only closed-page Reload `C/work.lua:207-212`) | N/A-platform | N/A-platform | OK? | — |
| Browser annotate; agent takeover bar | `browser_annotate.odin`, `browser_agent.odin:1302-1338` (kept) | OK? (still drawn natively; placement in the Lua layout not checked) | N/A-platform | N/A-platform | OK? | — |
| App tabs and the New app tab form | `app_tab.odin` (kept) | OK `C/work.lua:264-302` | PARTIAL (command only) | N/A-platform | PARTIAL | — |
| Atlas view tab | `L:ui_atlas*.odin` | OK `R/:221` (`atlas_view` → `deckhand.atlas`) | OK | OK | OK | — |
| Files-only session / project IDE | — | OK `C/ide.lua` | PARTIAL (§8) | PARTIAL | PARTIAL | — |

## 8. Left column: Files/IDE, worktrees, jobs, project search (W00 §3.3)

| Feature | Legacy | Mac Lua | Web | Phone | Status | Fix note |
|---|---|---|---|---|---|---|
| Project Files tree: expand, filter, pages, errors with Retry | `L:ui_files.odin` | OK `C/ide.lua:50-116,262-277` | MISSING (`entries`, `visible` and `root` are path-gated `src/core/ui_view.odin:389,396-402`) | MISSING (compact shows open files only `C/ide.lua:394-404`) | PARTIAL | A path-relative listing for the web scope, naming the host (Web-and-Phone). |
| New file / New folder / Rename (F2) | `L:ui_files.odin:1285-1290,1328-1334` | OK `C/ide.lua:149-151,193-235` | MISSING | MISSING | PARTIAL | — |
| Trash and Undo | `L:ui_files_undo.odin:3-10` (undoes create, rename, move, copy and Trash; ⌘Z; toast Undo) | PARTIAL (Undo Trash only `C/ide.lua:165-168`) | MISSING | MISSING | PARTIAL | Bring undo back for create, rename, move and copy. |
| Cut/Copy/Paste, Duplicate, multi-select range, batch actions | `L:ui_files_clip.odin` | OK `C/ide.lua:17-40,157-186,442-470` | MISSING | N/A-platform | PARTIAL | — |
| Drag-move in the tree; Finder drop into the tree | `L:ui_files_drops.odin`, `L:files_drops_darwin.odin` | OK? `C/ide.lua:121-131,416-440` (confirm Copy here / Move here) | N/A-platform | N/A-platform | OK? | — |
| Drag out to Finder | `L:files_drag_out*.odin` (W00 said keep) | MISSING (files deleted; no `*drag*` file left in `src/`) | N/A-platform | N/A-platform | **MISSING** | Restore the native drag-out from a tree row. |
| Show ignored files | `L:ui_files.odin` | OK `C/ide.lua:153` | MISSING | MISSING | PARTIAL | — |
| Reveal in Finder; open preview / Keep | `L:ui_files.odin:1294,1323` | OK `C/ide.lua:225,315` | N/A-platform | N/A-platform | OK | — |
| Project search (⇧⌘F) | `L:project_search.odin:1-40` (case and regex toggles, path filter, 2000 matches, background worker) | PARTIAL `C/project_search.lua:10-28` (case-sensitive substring only; 200 cap; no regex or path filter) | MISSING (closed on web `C/project_search.lua:7`) | MISSING | PARTIAL | Add case, regex and path filter. Web needs a core search command. |
| Worktree / checkout switcher | `L:ui_worktrees.odin` | PARTIAL (§5) | PARTIAL | MISSING? | PARTIAL | — |
| Jobs list: scope filters, search, kill switch, run, stop, pause, enable, delete, reassign, history, log, report | `L:ui_jobs.odin` | OK `C/jobs.lua:88-226,258-284` | PARTIAL (Edit note and report hidden) | OK | PARTIAL | — |
| Job details in the Inspector | — | OK `C/inspector.lua:275-303`; `C/jobs.lua:200-226` | OK | N/A-platform | OK | — |
| Settings-files tree (`Left_Tab.Settings`) | `L:ui_files.odin` (tree mode) | OK, Settings › Sessions & files › Configuration files `C/settings.lua:570-624` | N/A-platform ("Open a session on this Mac") | N/A-platform | OK | — |

## 9. Inspector (W00 §3.4)

| Feature | Legacy | Mac Lua | Web | Phone | Status | Fix note |
|---|---|---|---|---|---|---|
| Agent panels: rows, folding, actions, confirm | `L:ui_panel.odin` | OK `C/inspector.lua:46-160` | OK (actions "At your Mac" `C/inspector.lua:101`, User_Here) | OK `W/PhoneInspector.tsx` | OK | — |
| Elapsed timers (1 Hz) | `L:ui_panel.odin` | PARTIAL? (parsed from the row text `C/inspector.lua:76-77`; no tick) | PARTIAL? | PARTIAL? | PARTIAL? | Check that the elapsed time advances between panel updates. |
| Panel prompt (steer or reply to a worker) | `L:ui_panel.odin` | OK `C/inspector.lua:50-60` | N/A-platform | OK `W/Host.tsx:152-157` | OK | — |
| Pause / resume a worker | — (Study 03 proof) | OK when the panel row offers it | N/A-platform | MISSING (toast "not available from the phone yet" `W/Host.tsx:161`) | PARTIAL | The Web-and-Phone proof requires pause/resume on the phone. |
| Action items: section and answer | `L:ui_action_item.odin` | PARTIAL (§6) | N/A-platform | N/A-platform (`W/Host.tsx:163`) | PARTIAL | — |
| Confirmation (protected) | `L:ui.odin` confirm_bar | OK `R/:84-93`; `C/inspector.lua:229-235` | OK `W/Renderer.tsx:439-497`; `A/App.tsx:429` | OK | OK | — |
| Crew, Todos, Background shells | `L:ui_panel.odin` | OK `C/inspector.lua:120-165,380-383` | OK | OK | OK | — |
| Mod panels (new `inspector.sections` slot) | — | OK `C/inspector.lua:472,500` | OK | OK | OK | — |
| Legacy mod panels / bars / styles | `L:ui_mod_surfaces.odin` | BROKEN (X4) | BROKEN (X4) | PARTIAL (panels only `W/inspector.ts:222`) | **BROKEN** | — |
| Atlas health card and model | `L:ui_atlas.odin` | OK `C/inspector.lua:360-375` | OK | OK | OK | — |
| Context section (harness, model, tools) | — | OK `C/inspector.lua:215-225` | OK | OK `W/Host.tsx:119` | OK | — |
| Usage per account | `L:ui_usage.odin` | OK `C/inspector.lua:170-212,392-405` | OK | OK | OK | — |
| Phone pull-up states: collapsed, peek, expanded | — (Study 03) | N/A | N/A | OK `C/inspector.lua:480-505`; `W/PhoneInspector.tsx` | OK | — |

## 10. Settings overlay shell (W00 §3.5)

| Feature | Legacy | Mac Lua | Web | Phone | Status | Fix note |
|---|---|---|---|---|---|---|
| Search, category rail, subpages, jump to a row | `L:ui_settings_page.odin` | OK `C/settings.lua:5-31,533-550,747-790` | OK | OK compact list | OK | — |
| Dirty confirm, Esc unwind, return to the prior pane | `L:ui_settings_page.odin` | OK `C/instructions.lua:83-95`; `C/settings.lua:776-796` | OK | OK | OK | — |
| Owner-only rows ("Only you, at this Mac") | — | OK `C/settings.lua:210` | OK | OK | OK | — |
| The 13 legacy sections mapped to the new pages | `L:core/settings_registry.odin` | OK? (page map `C/settings.lua:6-31`; rows not checked here) | OK? | PARTIAL? (desktop-only rows) | PARTIAL? | Row-level parity is another audit's. |
| Usage page | `L:ui_usage_page.odin:1-10` (centre page, Today/7d/30d, per-model) | PARTIAL: an overlay `C/usage.lua:82-118`; resets shown in UTC `C/usage.lua:20-24` | PARTIAL | PARTIAL | PARTIAL | Show resets in local time. |

## 11. Atlas and Ship's Log (W00 §3.6)

| Feature | Legacy | Mac Lua | Web | Phone | Status | Fix note |
|---|---|---|---|---|---|---|
| Atlas shell: identity, the way back, section tabs | `L:ui_atlas.odin` | OK `C/atlas.lua:452-490` | OK | OK compact `C/atlas.lua:473-476` | OK | — |
| Chat (Home terminal) and Start Atlas | `L:ui_atlas.odin` | OK `C/atlas.lua:41-50` | OK | OK | OK | — |
| Banners: health, receipts, notes | `L:ui_atlas_banner.odin` | OK `C/atlas.lua:479-483` | OK | OK | OK | — |
| Inbox: active kinds, retired dismiss-only, Undo last approval | `L:ui_atlas_inbox*.odin` | OK `C/atlas.lua:53-100` | N/A-platform (User_Here) | N/A-platform | OK | — |
| Inbox keyboard triage A / D / X | `L:ui_atlas_inbox.odin:3,604-630` | MISSING | N/A-platform | N/A-platform | **MISSING** | Add keybindings on a focused card. |
| Insights / cases: Open, Muted, Closed; Investigate, Mute, Resolve, Draft issue, Evidence | `L:ui_atlas_cases.odin`, `L:ui_atlas_evidence.odin` | OK `C/atlas.lua:173-278` | OK (owner actions at the Mac, as at baseline) | OK (same) | OK | — |
| Loop v4 Findings and merge | `L:web/atlas/Findings.tsx` | OK `C/atlas.lua:20-27,210-225` | OK | OK? | OK | — |
| Fix Session preview, isolated preview, open | `L:ui_atlas_fix_session.odin` | OK `C/atlas.lua:120-170,204-205` | OK (Open at the Mac, as at baseline) | OK (same) | OK | — |
| Memory: search, curate, Remember, edit, rebuild, recall toggles | `L:ui_atlas_memory*.odin` | OK `C/atlas.lua:300-370` | OK (toggles at the Mac, as at baseline) | OK (same) | OK | — |
| Ship's Log: kinds, integrity, Undo, Undo since, pause learning, dismissed, restore | `L:ui_atlas_history.odin` | OK `C/atlas.lua:385-445` | OK (Undo since at the Mac, as at baseline) | OK (same) | OK | — |
| Atlas tabs Instructions & Skills, Mods, Jobs | `L:ui_atlas_skills.odin`, `ui_atlas_mods.odin` | OK, relocated to Settings, Tool library and All jobs (links `C/atlas.lua:487-490`) | OK | OK | OK | — |
| Curator, metrics and hygiene cards | `L:core/atlas_metrics.odin` (#619) | — | — | — | N/A-retired | — |
| Retired proposal kinds (memory, skill, …) as live cards | #621 | dismiss-only `C/atlas.lua:55,84-86` | — | — | N/A-retired | — |

## 12. Notifications, mods, web-only and phone flows (W00 §3.7, §4)

| Feature | Legacy | Mac Lua | Web | Phone | Status | Fix note |
|---|---|---|---|---|---|---|
| Web Push opt-in and test; PWA install | `L:web/Bell.tsx` | N/A | OK `A/App.tsx:680` | OK | OK | — |
| OS notification click goes to a destination | `notifications.odin` (kept) | OK | N/A-platform | OK (service worker) | OK | — |
| Restart without mods; safe mode; pre-Lua recovery | `L:ui_settings_mods.odin` | OK (`src/uilua/reload.odin:397-405`; Edit UI) | OK `W/Host.tsx:87-94` | OK | OK | — |
| Text size per device | `L:actions.odin` | OK | OK `A/App.tsx:647` | OK (pinch) | OK | — |
| Copy, link and select sheets | `L:web/Overlays.tsx` | N/A | OK `A/App.tsx:477-595` | OK | OK | — |
| Pairing and Unpair | `L:web/ui/pair.ts` | N/A | OK `A/App.tsx:606-640` | OK | OK | — |
| Linux core-only host (no window) | — | N/A | BROKEN? (X1/X2) | BROKEN? | **BROKEN?** | Prove one intent and one command end to end on Linux. |
| Phone top-level destinations: Bridge · Projects · Atlas · More | — (Web-and-Phone) | N/A | N/A | PARTIAL: a "Bridge" drawer `C/bridge.lua:97-108`; no More; All jobs, workspace tools and Tool library only through Search (`C/navigation.lua:26` hides them) | PARTIAL | Add a bottom destination bar with a More sheet (jobs health, device, text size, appearance). |
| Phone session header: title, subtitle, question count, tools | `L:web/Phone.tsx` | N/A | N/A | OK `W/Host.tsx:104-115` | OK | — |
| Phone tab strip: agent, shell, changes, plus Crew/Context links | `L:web/Phone.tsx` | N/A | N/A | OK `W/Host.tsx:117-120` | OK | — |
| Phone header swipe to the next waiting target | `L:web/Phone.tsx:126-156` | N/A | N/A | MISSING | **MISSING** | — |
| Phone attention-first Deck home with inline actions | `L:web/Deck.tsx:1-90` | N/A | N/A | MISSING | **MISSING** | — |
| Questions list across sessions, from the Bridge | — (Web-and-Phone "Questions are not session state") | PARTIAL (the count badge `C/bridge.lua:13` is not clickable) | PARTIAL | PARTIAL (the header count jumps to the session's section `W/Host.tsx:108`) | PARTIAL | — |
| Hide global navigation while typing | — | N/A | N/A | OK `W/uitree.css:473-478` | OK | — |

## 13. Polish gaps per screen (vs the Study 06 / Study 03 demos)

These are what the demo shows vs what the Lua renders. Render-based notes cite the PNGs; their commit is unknown.

**Global**
1. **Type hierarchy is flat** (X5). The demo page titles are large display headings: "All jobs", "What's active where?", "Instructions" (`refs/13_jobs.png`, `refs/15_ide.png`, `refs/04_settings_general.png`). Lua titles are `weight="semibold"` (e.g. `C/jobs.lua:269`, `C/settings.lua` page headings), and native enlarges only bold+heading (`src/ui_tree.odin:987-988`). The "All jobs" hero renders at body size (`jobtest.png`).
2. **No motion** (X6): selection, hover, open and sheet transitions and the status flash are all missing. Web has some CSS transitions (`W/uitree.css:112,263-265`); native has none outside the split.
3. **Glyphs used as icons:**
   - `"★"`/`"☆"` text for pins (`C/sidebar.lua:62`, `C/picker.lua:92`)
   - `"ⓘ"` for info (`C/sidebar.lua:56`)
   - `"…"` labels (`C/sidebar.lua:237`)
   - `"×"` on Deck cards (`C/deck.lua:21`)
   The demo uses a pin icon, shown only on pinned rows, and line icons. Web falls back to a dot for `mark_permission`, which is missing from `ICONS` in `W/Renderer.tsx`.
4. **Empty states are missing or bare.** No Bridge empty state (`C/sidebar.lua:405` covers only filtered lists). The Deck with zero sessions shows only its header (`C/deck.lua:33-36`). Atlas "Start Atlas" is a small unfilled button (`C/atlas.lua:45-49`; `r2-atlas.png`), where the demo uses a primary CTA.

**Desk (`refs/01_desk.png` vs `desk-r3.png`)**
5. The app top bar is missing: brand, global "Jump to a session, file or command ⌘K" pill and Fleet/Busy pills. Only the Bridge header icons remain (`C/bridge.lua:48-58`).
6. Bridge rows lack the age, and a hover pin shows only on pinned rows. Lua shows ★ on every pinned row and ⓘ always (`C/sidebar.lua:56-63`).
7. The tab strip shows × on every unpinned tab (`C/work.lua:310-313`). The demo shows × quietly and only on the hovered or active tab.

**Start work (`refs/09_new_session.png` vs `r3-09_new_session.png`)**
8. "Open" is plain text (`C/picker.lua:193`). The demo uses a tinted pill.
9. Every project row shows ☆ (`C/picker.lua:92-93`). The demo shows a pin only on pinned rows.
10. Fixed heights `h = 586/540`, list `h = 215` (`C/picker.lua:103,326`) can clip on short or phone viewports with the keyboard up.

**Atlas (`refs/02_atlas.png` vs `r2-atlas.png`)**
11. Inspector "Model · Default" badge (`C/inspector.lua:366-370`). The demo has a labelled select showing the current model.
12. The Inbox badge is a separate node after the tab (`C/atlas.lua:462-464`). The demo uses an inline count chip.
13. Start Atlas is not a primary button (item 4).

**Jobs (`refs/13_jobs.png` vs `jobtest.png`)**
14. Job rows lack the tinted status tile (✓, ⏸, !). Lua shows a bare glyph.
15. Run folders are absolute and overflow the right rail. The detail tabs have a fixed `w = 274` (`C/jobs.lua:213`), wider than the minimum Inspector width (240, `R/:156`), so they clip ("Ru…" in `jobtest.png`).
16. The demo abbreviates folders to `~/…`. Lua passes `j.folder` raw (`C/jobs.lua:207`).

**Settings (`refs/04_settings_general.png` vs `r3-04_settings_general.png`)**
17. Close to the demo. The page heading is smaller and the "Edit here →" chips render as plain text buttons. Minor.

**Deck (legacy vs `C/deck.lua`)**
18. Cards have no message preview, age or machine chip, and there is no summary line. The legacy layout is documented in `L:ui_deck.odin:7-31`. Needs-you cards are not tinted.

**Bell (`C/notifications.lua`)**
19. No relative time and no Today/Earlier grouping. Every row carries a Read/Unread badge (`C/notifications.lua:30`), which is visual noise compared with legacy's dot-plus-weight treatment.

**Usage (`C/usage.lua:20-24`)**
20. Reset times show as "Reset Thu 14:00 UTC" rather than local time.

**Phone (`Phone-Study.png` vs `polish_web_phone_dark.png`)**
21. The floating "This browser" `…` (`A/app.css:301-305`) sits next to the session header's own `…` (`W/Host.tsx:111`), giving two identical-looking buttons top right.
22. There is no bottom destination bar (Bridge · Projects · Atlas · More).
23. The Inspector matches the study well. The session tab strip adds Crew/Context as link buttons (`W/Host.tsx:117-120`) rather than tabs.

**Desktop web (`polish_web_desktop_dark.png`, commit unknown)**
24. The address-bar icons rendered as unlabeled dots in that capture. The current `ICONS` covers them except `mark_permission`, so recapture at HEAD before acting.

## 14. Prioritised top gaps

The order weighs the user's priority of feature parity first, then reach (how many surfaces or users), then severity.

| # | Gap | Where | Status | Why first |
|---|---|---|---|---|
| 1 | X1: web/phone Lua intents may never reach the core | `src/core/ui_supervisor.odin:547-551`; `src/uilua/headless.odin:109-115` | BROKEN? | If true, most web and phone controls do nothing. Verify first. |
| 2 | X2: native-only actions on web (Changes select/Open, IDE refresh, Setup) | `C/changes.lua:110,125`, etc. | BROKEN? | Inert buttons on web; Changes review is broken on web and phone. |
| 3 | X4: legacy mod panels, bars and styles not drawn on Mac/desktop web | `src/lua_sandbox/mod_vm.odin:40-52` | BROKEN | Existing user mods and shipped examples fail silently. |
| 4 | Phone home Deck with inline Confirm / Send now / Reply regressed; header swipe regressed | `L:web/Deck.tsx:45-90`; `L:web/Phone.tsx:126-156` | MISSING | Regression of shipped phone flows (Web-and-Phone: "Keep these"). |
| 5 | X3: no long-press, so context menus are unreachable on iOS | `W/Renderer.tsx:618-626` | MISSING? | Project, session, tab and machine menus are unreachable on iPhone. |
| 6 | Dim inactive panes setting is a no-op; focus glide gone | `src/core/settings_registry.odin:151`; `L:ui_pane_motion.odin:109` | BROKEN | A visible setting that does nothing. |
| 7 | Tab drag, reorder and drag-to-pane missing; directional move missing | `src/ui_tree.odin:2222-2300`; `C/work.lua:77-103` | MISSING | Core desk interaction lost. |
| 8 | Deck view reduced to Open/Pin/× | `C/deck.lua:3-36` | PARTIAL | The fleet-at-a-glance surface lost its content. |
| 9 | Project context menu: Move up/down, New job for project, New session on <machine>, per-account and with-flags tab rows | `C/picker.lua:250-272` | PARTIAL | Many legacy entry points. |
| 10 | Session menu: pi rename, Move up/down, Continue on <machine> from a row | `C/sidebar.lua:296-345` | PARTIAL | — |
| 11 | Bridge keyboard navigation (↑↓ from filter, Enter, Space = Peek) | `C/sidebar.lua:386-407` | MISSING | Keyboard-first workflow lost. |
| 12 | Palette: no live actions on web (13 fixed rows); Mac lacks Tab, Machine, Page, Folder and Problem kinds, fuzzy match and a recents list | `C/palette.lua:10-24,111-117` | PARTIAL | The palette is the web's main reach into actions. |
| 13 | Files: drag-out to Finder deleted; undo covers Trash only; single-file menu rows missing | `C/ide.lua:165-235` | MISSING/PARTIAL | W00 said keep the drag-out. |
| 14 | Desktop web and phone IDE have no Project Files tree | `src/core/ui_view.odin:389-402` | MISSING | W00 target "same" for desktop web. |
| 15 | Peek: no Open or Next/Previous; no phone Peek | `C/sidebar.lua:393-395`; `C/fleet.lua:55` | PARTIAL | — |
| 16 | Setup sheet lost the Chats folder, multi-account and layout steps | `C/setup.lua:93-140` | PARTIAL | First-run accounts choice. |
| 17 | Job sheet lost the model, steps, access, notify and advanced fields; web cannot edit | `C/job_sheet.lua:19-68` | PARTIAL | — |
| 18 | Mod prompt not rendered on web/phone | `src/ui_mod_prompt.odin` only | MISSING | A mod blocks while the user is on a browser. |
| 19 | Holder-lost status hidden on web/phone | `C/work.lua:428` | MISSING | Recovery visibility. |
| 20 | Phone: pause/resume worker is a toast; answer is a no-op | `W/Host.tsx:161-163` | MISSING | The Study 03 proof journey. |
| 21 | Project search: no regex or path filter; absent on web | `C/project_search.lua:7-28` | PARTIAL | — |
| 22 | Worktree menu: Show changes, Open terminal, Reveal, Copy path/branch | `C/work.lua:401-425` | PARTIAL | — |
| 23 | Action item: cannot edit a queued answer | `C/answer.lua:47` | PARTIAL | — |
| 24 | Phone destinations (Bridge · Projects · Atlas · More) and the Bridge filter | `C/bridge.lua:97-108`; `C/sidebar.lua:411-423` | PARTIAL | Phone IA per Web-and-Phone. |
| 25 | Type scale (X5) and motion (X6) missing from the UI API | `ui/api.lua:37-80` | PARTIAL | Root cause of most polish gaps. |
| 26 | Hidden desktop entry points: Search, Deck, Usage, New Dry Dock only via right-click on New… | `C/bridge.lua:82-94` | PARTIAL | Discoverability (browser ⌘K may be reserved). |
| 27 | Image view on web/phone | `W/Surfaces.tsx:204-213` | MISSING | — |
| 28 | Bell: no ages or grouping; Usage resets in UTC | `C/notifications.lua`; `C/usage.lua:20-24` | PARTIAL | — |

## 15. Method and limits

**Method.**
- Legacy features came from `git show` / `git grep` at `643a9c1d`.
- New behaviour came from reading `ui/deckhand/**`, `src/ui_tree.odin`, `src/ui_host_bridge.odin`, `src/core/ui_view.odin`, `src/core/ui_supervisor.odin`, `src/uilua/*` and `web/src/uitree/**`.
- Polish notes came from viewing `refs/01,02,04,09,13,15`, `Phone-Study.png` and the renders named above.

**Not done.** No build, scene, app launch or browser run. Every runtime claim marked `?` needs a live check. X1 is the most important of these.

**Counts.** These were regenerated from this file with:
`awk '/^## 2\./,/^## 13\./' PARITY-SURFACES.md | awk -F'|' '/^\| / && NF>=9 && $2 !~ /Feature|Target|Overlay|---/ {print $(NF-2)}' | sed -E 's/[ *]//g' | sort | uniq -c`.
It reads the 7-column tables of §2–§12 only (§1 and §14 have 5 columns). The Status cells were recomputed from the platform cells by the rule in the Summary.
