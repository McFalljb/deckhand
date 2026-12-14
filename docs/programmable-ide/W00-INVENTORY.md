# W00 inventory and feature placement audit at 643a9c1d

This was a read-only audit. Worktree: `deckhand-worktrees/programmable-ide`, branch `feat/programmable-ide`, HEAD `643a9c1d419710a75b7ac17a0f461774065a4175`. That equals `origin/main` and tag `v0.25.0`, and `git status` is clean. Submodules: clay `e6cc369`, ghostty `v1.4.0`, sokol-odin `cdef8e5`. No repository files were edited. The only side effect is ignored build output under `build/`, from one test run (see §5).

Planning baseline drift: Release-Coverage.csv was built from `62ed8a83`. Its 169 palette rows and 124 shortcut rows still match the current `docs/GUIDE.md` tables exactly: the script found 0 removed and 0 added. The drift is in the code, not the docs (see §1 and §2).

---

## 1. Exact counts at 643a9c1d

| Inventory | Count | Source and method |
|---|---|---|
| **Actions**: static `ACTIONS` rows | **250** unique ids, no duplicates | `src/actions.odin:67-1048`, from `{id = "…"` rows |
| Palette-documented actions | 169 rows | `docs/GUIDE.md` "All palette actions" (4924–5099). Several ids share one doc row (tab_1..9, session_1..6, the bell grid, settings-only toggles) |
| Extra shortcuts (not actions, not menu) | 14 | `SHORTCUTS_EXTRA`, `src/actions.odin` |
| **Menu bar** top-level menus | 6 | Deckhand, File, Edit, View, Window, Help (`src/menubar.odin` `MENUBAR`) |
| Menu nested submenus | 2 | View › Appearance, View › Look (8 `sub =` in total, including the 6 top-level menus) |
| **Menu leaf items** | **114** | 96 action items, 1 aliased action item (`settings_tab` → `settings`) and 17 non-action items (8 AppKit natives plus 9 key items: undo, redo, cut, copy, paste, select_all, find_replace, find_next, find_prev). 17 separators |
| Unique actions reached from the menu | 96 of 250 | |
| **Core commands** (`COMMAND_SPECS`) | **421** | `src/core/command_table.odin`. Of these: `who = .Internal` 51, `long_running` 41, retired stubs that always refuse or are kept for compatibility 14 (§2) |
| **Settings registry entries** (`SETTINGS`) | **77** | `src/core/settings_registry.odin:144-240`. By section: Agents 27, Sessions 12, Atlas 11, Appearance 10, Machines 8, Jobs 4, Notifications 3, Mods 2 |
| Settings sections, groups and file groups | 13, 4, 21 | `Setting_Section`, `Setting_Group`, `SETTINGS_FILE_GROUPS`. Instructions, Subagents, Skills, Policies and Project have **no registry rows**: they are bespoke pages (`ui_settings_*.odin`) |
| **Tab_Kind variants** | **9** | `Pi_Tab, Shell_Tab, Editor_Tab, Changes_Tab, Markdown_Tab, Browser_Tab, App_Tab, Claude_Tab, Atlas_View_Tab` (`src/core/state.odin:46`), mirrored by `Tab_Kind_Id`. Codex, Antigravity and Copilot are `Claude_Tab` with `Harness` `.Codex`, `.Agy` or `.Copilot`. Image view is an `Editor_Tab` variant |
| Harnesses | 5 | `Harness :: enum {Pi, Claude, Codex, Agy, Copilot}` (`src/core/sidebar.odin:119`). `Session_Agent` has 3 values: Pi, Claude, Files |
| Window overlay kinds | 14 | `Overlay` enum (`src/ui_bell.odin:435`): Peek, Bell, Settings (quick-settings popover), Shortcuts, Setup, Palette, Menu, Picker, Deck, Settings_Page, Job_Sheet, Action_Item, Outline, Mod_Prompt |
| Centre routes | 6 | Settings page, Usage page, Project search, Deck view, pane tree (tabs), plus Atlas (Home session) with its banners (`src/ui.odin:876-895`) |
| Left column tabs | 4 | `Left_Tab`: Sessions (with `Sidebar_View` Projects and Attention), Files, Settings (pi settings-file tree), Jobs |
| Atlas tabs | 8 | `Atlas_Tab`: Chat, Inbox, Memory, Skills_Rules ("Instructions & Skills"), Mods, Jobs, History_Safety ("Activity & Audit"), Insights ("Insights & Problems"). `Atlas_View` has 7, with no Chat |
| Context-menu targets | 17 | `Menu_Target` union (`src/ui_sidebar.odin:188`) |
| Bars over the centre | 11 | update, pi reload, Claude reload, holder lost, dead tab, quit notice, confirm bar, mod bars, Atlas banners, held texts (ui_claude), browser bars |
| **UI source files** | `src/ui_*.odin` **66** non-test; 153 non-test `src/*.odin` | Plus the non-`ui_` screen builders: palette, project_search, term_search, diff_view, markdown_view, image_view, toast, quit_notice, drawer, editor_finder, browser_polish/annotate |
| **"UI screens"** (no enum exists; this is a derived count) | **54** | 6 centre routes + 4 left tabs + 14 overlays + 9 tab kinds + 13 Settings sections + 8 Atlas tabs. These overlap (the Deck is both an overlay and a route), so W01 should ratify the list |
| Web client | 26 files in `web/src/app`, 10 in `web/src/app/atlas`, 24 test files in `web/tests` | Routes `home`, `session` and `deck` (`nav.ts`). Overlay kinds 8: menu, bell, sheet, link, copy, atlas, select, panels (`ctx.ts`) |
| Scenes | 102 | Tiers: required 16, full 71, manual 11, paid 4 (`tests/scenes.txt`) |

## 2. Retired items (#619–#621): do NOT revive

All of these keep **wire-only stubs**: grow-only commands that always refuse, or legacy persisted fields. Do not give them a Lua component, a Settings row, a web or phone card, or a palette action. Persisted legacy Inbox cards stay **dismiss-only**.

**PR #619 (d7898370): curators, telemetry, metrics, native memory import.**
- Deleted: `core/curator.odin`, `curator_sweep.odin`, `atlas_metrics.odin`, `exposure_log.odin`, `routing_telemetry.odin`, `native_memory_import.odin`.
- Stub: `curator_report` refuses ("curator report was retired; use Loop v4 Fixes").
- Gone for users: the weekly Curator report and its job note (turned off once on migration), North Star, exposure and routing metrics, recall decay and holdout quarantine, and Claude Code and Codex native memory import. The Atlas hygiene and metric cards are retired.

**PR #620 (2bb329bb): /learn review loop, auto-investigate, session clusters.**
- Deleted: `review_loop.odin`, `atlas_auto_investigate.odin`, `session_clusters.odin`.
- Stubs: `review_digest`, `review_run` and `session_clusters` refuse. `set_review_enabled`, `set_review_budget` and `set_atlas_auto_investigate` are compatibility-only.
- Settings rows removed: `review_enabled` ("Session reviews enabled"), `atlas_auto_investigate` ("Auto-investigate") and `review_daily_token_budget` ("24h review token budget").
- Kept but relabelled: `review_model` is now "Atlas learning model…" and aliases `atlas_model`.
- State fields `review_disabled`, `review_daily_token_budget` and `atlas_auto_investigate` are persisted compatibility only.

**PR #621 (643a9c1d): instruction rules, skill patches, AGENTS.md proposals, typed staging.**
- Deleted: `instruction_rules.odin`, `skill_patch.odin`, `agents_md_proposal.odin`, `atlas_typed_staging.odin`, `tools/deckhand-cli/rules.odin`, `tests/cmd/subagent_lint.*`.
- Stubs: `rule_list`, `rule_propose`, `rule_approve`, `rule_prune`, `rule_drift_lint` and `agents_md_propose` refuse.
- `atlas_overview.pending_rules` is always 0.
- Retired proposal kinds, which render only as dismiss-only "(retired)" cards (web `RETIRED_PROPOSAL_KINDS`): `memory`, `skill`, `subagent_profile`, `skill_patch`, `rule_proposal`, `triggered_lesson`, `hygiene_cleanup`, `agents_md_promo`.
- The only active proposal kinds are `fix_brief`, `policy` and `customization`.

**Earlier retirements, still stubs:**
- `synthesis_run` (Harness v3 PR 7), which says "use Investigate on a Case".
- `chats_readonly` / `Set_Chats_Readonly` (#133), and the `Pi_Tab.readonly` wire field (always false).
- `Pop_Item.Chats_Readonly`: never drawn.
- `~/…/atlas/review.md`: never seeded or read.

**Coverage CSV rows that collide with retirements.** These Study 06 rows need a "retired / map to current" disposition, not a literal port:
- `app.js:622 review` (D11), `finish.js:2 proposal` and `applyProposal` (D11). Map these to fix_brief, policy and customization Inbox flows only.
- `library-actions.js resetRules`, `clearRules` and `globalRule`, plus `tools.js libraryRule` (D08). Map these to Settings → Instructions and harness overlays, not learned rules.
- D12 Dry Dock rows (25) must not acquire release, park, merge or archive lifecycle actions (START-HERE).

## 3. Feature placement matrix

**Component ID convention (proposal for W01 to ratify):** `deck.<region>.<component>`. Slots are `deck.slot.<name>`. Native-owned surfaces are `surface.<kind>`, placed by Lua and painted and inputted by Odin.

**Dispositions:**
- `same`: the same Lua component and the same action.
- `adapted`: the same component, with a compact or touch layout.
- `platform-only`: has a reason.
- `desktop-only`: on phone, has a reason.
- `GAP`: exists natively but is missing on web today (a 643a9c1d guide limit, GUIDE 4355-4360).

**W14 delete** lists Odin and Preact screen-builder code to remove after parity. Files marked **keep** are native primitives that stay.

### 3.1 Shell, navigation (the Bridge) and tabs

| Feature (native today) | Target Lua component | Desktop native | Desktop web | Phone web | W14 delete (keep = native primitive) |
|---|---|---|---|---|---|
| Root layout: left, centre, right; top bar and title-bar drag | `deck.root`, `deck.slot.navigator`, `deck.slot.work`, `deck.slot.inspector` | Lua over Clay | same (today: no right column, no resize = GAP) | adapted (one view; Bridge · Projects · Atlas · More) | `ui.odin` `ui_layout`/`centre`/`pane_tree_layout` placement; web `App.tsx` `Main` |
| Navigator: projects, sessions, chats tree; Open section; machine headers | `deck.navigator` (Bridge), `deck.navigator.row`, `deck.navigator.machine_header` | Lua | same (web `Sidebar.tsx` exists) | adapted (full-width list) | `ui_sidebar.odin` (2686 lines; keep its input-free helpers), web `Sidebar.tsx` |
| Filter field and quick chips (Running, Waiting, Pinned); per-browser filters | `deck.navigator.filter` | Lua | same (state is per client; must not rewrite the Mac's) | same | part of `ui_sidebar.odin`, `treefilter.ts` (keep the logic) |
| Attention view ("Sessions by attention") | `deck.navigator.attention` | Lua | same | adapted | `ui_sidebar.odin` `attention_list` |
| Sort, pin, hide, show hidden, rename project, add project, folders | `deck.navigator.menu.*` (actions `pin_*`, `hide_*`, `sort_*`, `rename_project`, `add_project`) | Lua | same (folder pick: say which host) | adapted (`add_project` uses a typed path on the host, never an upload) | sidebar menus in `ui_sidebar.odin` |
| Tidy projects, forget missing | `deck.navigator` plus Settings row | Lua | same | desktop-only (bulk admin) | — |
| Usage section (USAGE at the foot) and the full Usage page | `deck.inspector.usage`, `deck.page.usage` | Lua | GAP, then same | adapted (account usage in the Inspector's Expanded state) | `ui_usage.odin`, `ui_usage_page.odin` |
| Fleet pill (what needs you across machines) and Dock badge | `deck.toolbar.fleet` | Lua; the Dock badge is native (`win_os.odin`, keep) | same (no Dock: platform-only, OS badge) | adapted (Bridge counts) | `ui_fleet.odin` |
| Deck view (cards, Needs you inline actions) | `deck.page.deck` | Lua | same (web `Deck.tsx`) | adapted (attention-first Deck plus inline Confirm, Send now, Reply) | `ui_deck.odin`, web `Deck.tsx` |
| Peek (look at a waiting session over the centre) | `deck.overlay.peek` | Lua plus `surface.terminal` (read-only attach) | same | adapted (becomes the Inspector "Peek" state on phone) | `ui_peek.odin` |
| Next and previous needing you; mark unread; recent session; session_1..6 | actions only; `deck.navigator` consumes them | Lua or keybinding | same (browser-reserved keys need an alternative) | same (Next pill, header swipe) | — |
| Tab strip: per-pane tabs, drag, reorder, close and reopen, tab_1..9, protection | `deck.tabs.strip`, `deck.tabs.tab` | Lua; native drag and ghost engine kept (`panes_drag.odin`) | same (today: one strip, no drag = GAP) | adapted (compact strip: agent, shell, changes) | `tab_strip` in `ui.odin`; keep `closed_tabs.odin` model; web `TabBars.tsx` |
| Split panes: split, close, equalize, zoom, focus moves, dim, glide | `deck.panes.split` (Lua tree) plus `surface.*` leaves | Lua places, Odin paints and hit-tests | GAP, then same (desktop web must split terminal and editor at W06) | desktop-only (one active view by design) | keep `ui_panes.odin` input and `ui_pane_motion.odin` as primitives; delete the named-Clay geometry assumptions |
| Command palette (⌘K), recents, file mode (⌘P), `@` symbols, `:` line | `deck.overlay.palette` | Lua over the action registry | GAP, then same (⌘K is reserved in some browsers: provide an alternative) | adapted (search sheet) | `palette.odin`, `editor_finder.odin` (keep the fuzzy match `match.ts` and its Odin equivalent) |
| Unified picker (harness picker, models, accounts, worktree) | `deck.overlay.picker` | Lua | GAP, then same | adapted (sheet) | `ui_picker.odin` |
| Context menus (17 targets) | `deck.overlay.menu` plus per-target action lists | Lua | same (web `Overlays.tsx` Menu) | adapted (sheet or long-press) | menu code in `ui_sidebar.odin`, web `Overlays.tsx` |
| Toolbar: gear, bell, quick settings popover, shortcuts sheet | `deck.toolbar`, `deck.overlay.quick_settings`, `deck.overlay.shortcuts` | Lua | same (shortcuts list browser alternatives) | adapted (More) | `ui_toolbar.odin` |
| Toasts and tooltips | `deck.overlay.toast`, `ui.tooltip` | Lua; keep the Z layer registry | same (`Overlays.tsx` Toasts) | same | `toast.odin` layout (keep the queue), tooltip layout |
| macOS menu bar (6 menus, 114 items) | `deck.menubar` descriptor from the action registry | **protected native exception**: AppKit installs it, but the items come from the same Lua action registry | platform-only: no OS menu bar; the palette and menus give the same actions | desktop-only | `menubar.odin` `MENUBAR` table → generated from the registry; keep `menubar_macos.m` |
| Window detach and attach; separate core; quit-with-sessions notice | actions plus `deck.bar.quit_notice` | Lua bar, native lifecycle | platform-only: browser has no window lifecycle | desktop-only | `quit_notice.odin` layout |
| Explicit handoff: View here, Take Back, "Viewed in a browser" | `deck.overlay.handoff` | Lua (the Take Back bar) | same (already exists) | same (already exists; browser to browser also needs an explicit rule) | web `App.tsx` handoff panes; native bar code |
| Reconnecting pill, Disconnected / Try again | `deck.bar.connection` | Lua | same (exists) | same (exists) | web `App.tsx` |
| New session on another machine; continue a conversation elsewhere | actions plus `deck.overlay.menu` (`Menu_Handoff`) | Lua | GAP: decide; at least New session on machine | adapted | `ui_handoff.odin` |
| Setup, first-run sheet (4 steps, harness checklist) | `deck.overlay.setup`, `deck.setup.harness_checklist` | Lua | adapted (host-local folder picker: name the host) | desktop-only (onboarding needs host filesystem choices); show "set up at your Mac" | `ui_setup.odin`, `ui_harness.odin` |
| Update bar, check and install updates | `deck.bar.update` | Lua; the installer stays native | platform-only (shows "update at the host"; stale-client reload prompt is new) | adapted (notice only) | `ui_update.odin` |
| Holder-lost bar and recovery | `deck.bar.holder` | Lua plus **protected native fallback** (must render without Lua, D13) | same (status only) | same (status only) | `ui_holder.odin` (keep a minimal native fallback) |

### 3.2 Work surfaces (Tab_Kind)

| Feature | Target Lua component | Desktop native | Desktop web | Phone web | W14 delete / keep |
|---|---|---|---|---|---|
| Terminal tabs (pi, shell, Claude, Codex, Agy, Copilot): Ghostty VT, selection, links, IME, scrollback search, prompt jumps, text size | `deck.tab.terminal` wraps `surface.terminal` | **keep native** (`term_view*.odin`, ghostty) | same via xterm.js (keep `Term.tsx`, `termstream.ts`, `term.ts`) | adapted (composer, raw keys bar, quick-reply bar, Select text, pinch, ↓ Newest: keep all) | keep `term_view.odin`, `term_search.odin` engine, `term_links.odin`; delete only the chrome layout around them |
| Agent message composer, drafts per tab and device, `/`, ⇧Tab, Paste, Keys | `deck.composer` | Lua (new on native: Study 06 composer, D03; native terminal input stays primary) | same (exists as "Message composer") | same (exists) | web `Phone.tsx` `PhoneTerminal` composer → Lua component; keep `phone.ts` `ComposerDrafts` logic |
| Dead or exited tab bar (Restart, Close) | `deck.bar.dead_tab` | Lua | same (`ExitedBar`) | same | `ui_dead_tab.odin`, web `ExitedBar` |
| Harness bars: held texts (Send now, Drop), Claude and pi hot reload, Codex signed out, old version | `deck.bar.harness.*` from one bar descriptor | Lua | same (`TabBars.tsx`, `bars.ts`; Dismiss and Details become same) | same | `ui_claude.odin`, `ui_claude_reload.odin`, `ui_reload.odin`; web `TabBars.tsx` |
| Flags for a tab (per harness), Default flags… | `deck.overlay.flags` | Lua | GAP, then same | desktop-only (complex agent configuration, Web-and-Phone "More") | `ui_flags.odin` |
| Editor tab: buffer, multicursor, find and replace, go to line or symbol, outline, wrap, syntax, git gutter, diff vs HEAD | `deck.tab.editor` wraps `surface.editor`; `deck.overlay.outline` | **keep native** engine (`editor_*.odin`) | GAP, then same; **blocker: one document owner** (native owns unsaved buffers) | adapted (small targeted edits with revision check plus visible Save; no full editor) | keep the `editor_buffer/view/syntax/symbols/git/watch` primitives; delete the outline and bar layout |
| Image view | `deck.tab.image` wraps `surface.image` | keep `image_view.odin` | GAP, then same | same | — |
| Markdown tab: preview, edit, links, scroll | `deck.tab.markdown` (Lua `ui.markdown` over the native parser) | keep the `markdown.odin` parser and inline entities; the renderer becomes `ui.markdown` | GAP, then same | adapted | `markdown_view.odin` layout (2404 lines) once `ui.markdown` reaches parity |
| Changes tab: list, stage and unstage hunk, discard, commit, rich diff | `deck.tab.changes`, `ui.diff` | Lua plus the `diff_view` primitive | GAP, then same | adapted (full-width unified diff, file jump, anchored note) | `ui_changes.odin`; keep the `diff_view.odin` renderer or port it to `ui.diff` |
| Comments and Review Queue (pending comments, send now, ask-cancel) | `deck.inspector.review_queue`, `deck.overlay.comment_edit` | Lua | GAP, then same | adapted (anchored note back to agent) | `ui_comments.odin` |
| Browser tab (CEF): nav bar, find, zoom, devtools, downloads, popups, permissions, dialogs, external | `deck.tab.browser` wraps `surface.browser` | **protected native** (CEF texture) | platform-only: browser-in-browser is a separate engineering question (Web-and-Phone); show that it is at the host | desktop-only (same reason) | keep `browser*.odin`, `browser_cef.odin`; delete the `browser_polish.odin` bar layout → Lua |
| Browser annotate and comment mode | `deck.tab.browser.annotate` | protected native overlay plus Lua toolbar | platform-only (CEF) | desktop-only | `browser_annotate.odin` UI chrome |
| Browser agent takeover, handback, stop | `deck.bar.browser_agent` | Lua bar, native CEF | platform-only (agents' browser commands fail while a browser views: existing rule) | desktop-only | bar layout in `browser_agent.odin` |
| App tabs (engine bridge, `app_inspect`) | `deck.tab.app` wraps `surface.app` | **protected native** | platform-only: window-dependent surface; must name it | desktop-only | keep `app_tab.odin`; delete only the chrome |
| Atlas view tab (pinned Atlas management view) | `deck.tab.atlas_view` → reuses `deck.atlas.*` | Lua | same (web `AtlasViewPanel`; today three of them are "at the Mac" = GAP) | adapted | — |
| Files-only session (`Session_Agent.Files`) / project IDE | `deck.page.ide` (D05: Sessions · IDE · Jobs · Tools) | Lua | GAP, then same | adapted (Projects: files, changes, tools, jobs in context) | — |

### 3.3 Left column: Files, Worktrees, Jobs, Settings tree

| Feature | Target Lua component | Desktop native | Desktop web | Phone web | W14 delete / keep |
|---|---|---|---|---|---|
| Files tree: new file or folder, rename, Trash, copy and paste, drag in and out, drops, undo, ignored toggle, reveal | `deck.files.tree` | Lua; native drag-out and drops kept (`files_drag_out*`, `files_drops_darwin`) | GAP, then adapted (no Finder reveal or OS drag-out: platform-only) | adapted (browse and open; no drag) | `ui_files.odin`, `ui_files_clip.odin`, `ui_files_drops.odin`, `ui_files_open.odin`, `ui_files_undo.odin` |
| Project search (⇧⌘F) | `deck.page.project_search` | Lua | GAP, then same | adapted | `project_search.odin` layout (keep the search engine) |
| Worktree and checkout switcher, cleanup, new worktree session | `deck.files.checkout_switcher` | Lua | GAP, then same | adapted (show the checkout; switching is one step away) | `ui_worktrees.odin` |
| Jobs tab: list, run now, stop, pause all, resume, history, logs | `deck.jobs.list`, `deck.jobs.run_history` | Lua | GAP, then same | adapted (health, history, run and pause: Web-and-Phone "More") | `ui_jobs.odin` |
| Job sheet: new and edit form, schedule, owner, run dir, limits | `deck.overlay.job_sheet` | Lua | GAP, then same | desktop-only (complex jobs) | `ui_job_sheet.odin` (keep core `jobs_form.odin`) |
| Settings tree (`Left_Tab.Settings`: pi settings files) | `deck.files.settings_tree` (merge into the Settings overlay, D06) | Lua | GAP, then same | desktop-only (file editing) | the tree mode in `ui_files.odin` |

### 3.4 Right column: Inspector (D04)

| Feature | Target Lua component | Desktop native | Desktop web | Phone web | W14 delete / keep |
|---|---|---|---|---|---|
| Agent panels: rows, cards, folding, actions, confirm, 1 Hz timer; Todos, Subagents, Background from Claude | `deck.inspector.panel` (`ui.list` / `ui.card`) | Lua (the #577 wrap logic must move into `ui.text` wrapping, see §5) | same (today: a sheet = adapted; target: right column) | adapted (pull-up Inspector: collapsed, peek, expanded) | `ui_panel.odin` (652); web `Bars.tsx` `PanelRowView`, `Phone.tsx` `PanelsSheet` |
| Panel prompt (steer subagent…) | `deck.inspector.panel.prompt` | Lua | same | same (reply target separate from the main draft) | prompt code in `ui_panel.odin` |
| Action items: section plus the answer overlay | `deck.inspector.questions`, `deck.overlay.answer` | Lua | same (exists via Panels) | adapted (Questions list, separate drafts; never auto-open) | `ui_action_item.odin` (1624); web `ActionItemsSection` |
| Confirm bar (pending confirmations) | `deck.bar.confirm` | Lua; **protected** trusted rendering | same (`ConfirmBar`) | same | `confirm_bar` in `ui.odin`, web `ConfirmBar` |
| Crew: subagent workers, peer pi tabs | `deck.inspector.crew` | Lua | same | adapted (Crew section; reply, pause and stop with confirm) | — (new presentation over the existing Subagents panel and `pi_tab_*`) |
| Mod panels (`mod_panel_set`) and mod styles | `deck.inspector.mod_panel` (ordinary component, no legacy schema) | Lua | same (web `ModPanelView`) | same | `ui_mod_surfaces.odin` panel path; web `mods.ts` and `ModPanelView` |
| Atlas right-sidebar health card | `deck.inspector.atlas_health` | Lua | same | adapted | part of `ui_atlas.odin` |
| Context (host, path, checkout, harness, model, tools, D09) | `deck.inspector.context` | Lua (new) | same | adapted | — |
| Agent drawer (⌘J, Home pi terminal, pinned) | `deck.drawer.agent` plus `surface.terminal` | Lua | adapted (Atlas page is its own) | adapted (Atlas full-screen) | `drawer.odin` |

### 3.5 Settings overlay (D06): 13 sections, 77 registry rows

| Section (rows) | Target Lua component | Desktop native | Desktop web | Phone web | W14 delete |
|---|---|---|---|---|---|
| Settings shell: search, category nav, live search, dirty confirm, Esc unwind, return to the prior pane | `deck.overlay.settings`, `deck.settings.nav`, `deck.settings.search` | Lua | GAP, then same (owner-only rows show "Only you, at this Mac") | adapted (More: notifications, device, text size, appearance) | `ui_settings_page.odin` (2500), `ui_settings_md.odin` (628) |
| General & Appearance (10): appearance, look, text size, terminal text, reduce motion, dim panes, update checks, setup, shortcuts, control token | `deck.settings.appearance` | Lua | same; `control_token` is platform-only (`User_Here`, never a browser) | adapted (text size and appearance kept per device) | registry-driven rows |
| Sessions, Folders & Safety (12): keep sessions, separate core, tidy, folders, confirm policy, close confirm, rescan, refresh env, reload pi, restart Claude | `deck.settings.sessions` | Lua | same; folder pickers name the host | desktop-only except rescan (host admin) | — |
| Notifications (3): notify grid (bell, OS, sound × 4 groups), Dock badge, agent notify | `deck.settings.notifications` | Lua; OS banners native (`notifications.odin`, keep) | adapted: Web Push per browser (exists in Bell) | same (Web Push opt-in, iOS home-screen requirement) | — ; keep the web `push.ts` and `sw.js` primitives |
| Harnesses & Accounts (27): pi extensions ×7, status and install for pi, Claude Code, Codex, Antigravity and Copilot; accounts (Claude, Codex, Agy); plugins; MCP; skip permissions; Codex full access; Claude usage; default flags ×5 | `deck.settings.harnesses`, `deck.settings.harness.<pi\|claude\|codex\|agy\|copilot>` driven by the harness manifest | Lua; account add flows stay native (keychain) | adapted (status visible; account add is platform-only: credentials at the host) | desktop-only (complex agent configuration) | `ui_settings_sections.odin` (1049) |
| Instructions (bespoke): global AGENTS.md, per-harness overrides, effective preview, adoption | `deck.settings.instructions` | Lua plus `surface.editor` inside Settings | GAP, then same | desktop-only (shared definition editing) | `ui_settings_instructions.odin`, `ui_atlas_instructions.odin` |
| Subagents (bespoke): profiles CRUD, clone, archive, purge, adopt | `deck.settings.subagents` (Crew profiles) | Lua | GAP, then same | adapted: view active choices plus Undo; editing is desktop | `ui_settings_subagents.odin`, `ui_settings_subagents_view.odin`, `ui_atlas_subagents.odin` |
| Skills (bespoke): inventory, scope, trust, adopt, remove, new skill, verify | `deck.settings.skills` | Lua | GAP, then same | adapted (as Subagents) | `ui_settings_skills.odin`, `ui_settings_skills_md.odin` |
| Atlas & Learning (11): name, models ×3, atlas learns, prompt recall, cross-project memory, safety dials ×3, FTS retention | `deck.settings.atlas` | Lua | same (`User_Here` rows read-only on web) | adapted (view; change at Mac) | — |
| Policies & Guardrails (bespoke): runtime policies, harness overlays | `deck.settings.policies` | Lua | GAP, then same | desktop-only | `ui_settings_policies_mods.odin` (policies half) |
| Automation & Jobs (4): pause all, pi path, limits, show jobs | `deck.settings.jobs` | Lua | same | adapted (pause and resume only) | — |
| Extensions & Mods (2 plus bespoke list): mods enabled, allow hide rows, mod list, check, reload, disable, revert, restart without mods | `deck.settings.mods` plus the new `deck.ui` Edit UI and Restore default | Lua | adapted (mod reload is local-user-only today: name it) | desktop-only (Lua authoring and debugging) | `ui_settings_mods.odin`, `ui_settings_policies_mods.odin` (mods half) |
| Machines & Web Access (8): machines list, add, remove, connect, reachable, web access, listen, pair, devices | `deck.settings.machines`, `deck.overlay.web_pair` | Lua | platform-only for pair and enable (`User_Here`); devices list shown read-only | desktop-only; the pairing screen itself is web-only (`ui/pair.ts`) | `ui_web.odin`; machine-add in `ui_sidebar.odin` |
| This project (Project): project pi and Claude files | `deck.settings.project` | Lua plus `surface.editor` | GAP, then same | desktop-only | — |
| Project picker (shared by Skills, Subagents, Policies, Instructions) | `deck.overlay.project_picker` | Lua | same | adapted | `ui_project_picker.odin` |

### 3.6 Atlas (D11) and Ship's Log

| Feature | Target Lua component | Desktop native | Desktop web | Phone web | W14 delete |
|---|---|---|---|---|---|
| Atlas Control Center shell, distinct identity, way back | `deck.page.atlas` | Lua | same (`AtlasPage.tsx`, five tabs) | adapted (full screen, short tab names, Start Atlas) | `ui_atlas.odin` (1541), web `AtlasPage.tsx` |
| Chat (Home pi terminal) | `deck.atlas.chat` plus `surface.terminal` | Lua | same | same (composer) | — |
| Banners: Harness Health, Receipts, notes warning | `deck.atlas.banner.*` | Lua | same (exists) | same (exists) | `ui_atlas_banner.odin`, web `Pinned.tsx` |
| Inbox: fix_brief, policy and customization cards; keyboard triage A, D, X; retired cards dismiss-only | `deck.atlas.inbox`, `deck.atlas.inbox.card` | Lua | adapted: approve and dismiss are "at your Mac" today (`User_Here`); keep | adapted (same rule) | `ui_atlas_inbox.odin`, `ui_atlas_inbox_cards.odin`, web `atlas/InboxPanel.tsx` |
| Insights & Problems: Cases list, Muted, Closed, Investigate, Mute, Draft Issue, Problem details, Loop v4 Findings and merge | `deck.atlas.insights`, `deck.atlas.cases`, `deck.atlas.findings` | Lua | adapted (Investigate and Mute are at the Mac; Draft Issue and Preview Fix are allowed) | adapted (findings over dashboards; `loop_phone_merge` exists) | `ui_atlas_insights.odin`, `ui_atlas_cases.odin` (2095), web `CasesSection.tsx`, `Findings.tsx`, `InsightsPanel.tsx` |
| Evidence refs and the Evidence panel | `deck.atlas.evidence` | Lua | adapted (refs as copyable text; no transcript) | adapted | `ui_atlas_evidence.odin`, web `EvidenceRefs` |
| Fix Session: preview plus ordinary and isolated launch (Preflight: test all three) | `deck.atlas.fix_session` | Lua | adapted (Preview at web; Open is at the Mac) | adapted (same) | `ui_atlas_fix_session.odin` |
| Memory: browse, search, curate, Remember, edit, rebuild | `deck.atlas.memory` | Lua | same (`MemoryPanel.tsx`) | adapted | `ui_atlas_memory*.odin` (×3), web `MemoryPanel.tsx` |
| Activity & Audit (Ship's Log): ledger change log, kind filter, integrity check, Undo, Undo since, pause and resume learning and mods, safety meters, adopted and dismissed lists | `deck.atlas.log` (Ship's Log; alias `history_safety`) | Lua | adapted (Undo since and Resume are at the Mac: existing refusal) | adapted | `ui_atlas_history.odin`, web `ActivityPanel.tsx` |
| Instructions & Skills tab (`Skills_Rules`) | `deck.atlas.skills` reuses `deck.settings.skills` and `deck.settings.instructions` | Lua | GAP (today "at the Mac"), then same | desktop-only (editing) | `ui_atlas_skills.odin` |
| Atlas Mods tab and pending mod review | `deck.atlas.mods` reuses `deck.settings.mods` | Lua | GAP, then same (approve is a local user action) | desktop-only | `ui_atlas_mods.odin` |
| Atlas Jobs tab | `deck.atlas.jobs` reuses `deck.jobs.list` | Lua | GAP, then same | adapted | — |
| Atlas async ops infrastructure | not UI: becomes a `deck.view` and `deck.actions` subscription | — | — | — | `ui_atlas_ops.odin` (1298; move pending-reply tracking out of disposable components, Preflight §3) |

### 3.7 Notifications, mods and cross-cutting

| Feature | Target Lua component | Desktop native | Desktop web | Phone web | W14 delete / keep |
|---|---|---|---|---|---|
| Bell popover: unread, mark read, clear | `deck.overlay.bell` | Lua | same (`Bell.tsx`) | same | `ui_bell.odin` popover layout (keep `Overlay` bookkeeping in the layer registry) |
| Web Push opt-in, test push; PWA install, manifest, icons, service worker | `deck.overlay.bell.push_row` | platform-only (native has OS notifications instead) | same (exists) | same (exists; iOS needs a home-screen install) | keep `push.ts`, `sw.js`, `core/web_push.odin` |
| OS notification click → destination (not control) | action `notifications` | native (`notifications.odin`, keep) | platform-only | Web Push click → hash route (`SW_NAVIGATE`, keep) | — |
| Mod bars, mod style, mod register action, `mod_exec` | ordinary `deck.ui` extensions in slots | Lua (mod host isolated) | same | same (wide-only mod falls back without blocking) | `ui_mod_surfaces.odin` legacy schema path |
| Mod UI prompt (`deck.ui.input` / `pick`) | `deck.overlay.mod_prompt` | Lua; trusted modal ordering kept | same | adapted | `ui_mod_prompt.odin` |
| Restart without mods; safety fallback | `deck.recovery` plus **protected native fallback** (D13) | native pre-Lua recovery must exist | same (status) | same | keep a minimal native fallback |
| Safety dials (mods, memory, skills) and the ledger | `deck.settings.atlas.dials`, `deck.atlas.log` | Lua | same (view) | same (view) | — |
| Shortcuts sheet and keybindings | `deck.overlay.shortcuts`, `deck.ui` keybinding API | Lua | adapted (browser-reserved alternatives) | desktop-only (hardware keyboard: show the subset) | shortcuts layout in `ui_toolbar.odin` |
| Text size per device (⌘+, ⌘−, ⌘0; pinch) | action `text_*` | Lua | same (exists, per browser) | same (pinch exists) | — |
| Copy, link and select sheets | `deck.overlay.sheet.*` | n/a | same | same (exist) | web `Overlays.tsx` `LinkSheet`, `CopySheet`, `SelectSheet` |
| Unpair this browser; pairing screen | `deck.web.pair` | platform-only (native pairs via Settings) | same (exists) | same (exists) | keep `ui/pair.ts` until it is ported |
| Linux core-only host (web with no window) | the whole `deck.*` must evaluate windowless | n/a | **must** work (Web-and-Phone W05–W06) | must work | — |

**Generic primitives that stay as native foundations, not deleted at W14:** `ui_kit.odin` (measurement, clip; benchmark it, then expose it as `ui.*`), `ui_overlay.odin` (Z layers, turned into the explicit layer registry), `chrome_scroll.odin`, `scroll.odin`, `textfield.odin`, `text_*`, `font.odin`, `theme.odin` (tokens), `icons.odin`/`logos.odin`, `term_*`, `editor_*`, `browser*`, `app_tab.odin`, `frames.odin`, `tabhost*.odin`, `files_drag_out*`/`files_drops_darwin`, `win_os.odin`, `notifications.odin`, `menubar.odin` installer. On the web: `Term.tsx`, `term*.ts`, `touch*.ts`, `phoneinput.ts`, `link.ts`, `wire.ts`, `state.ts`, `push.ts`, `sw.js`, `windowing.ts`/`Windowed.tsx` (virtual list).

**Preact screen code to delete at W14** once the Lua web renderer has parity: `App.tsx` (shell part), `Sidebar.tsx`, `Deck.tsx`, `Phone.tsx` (screens; keep the logic in `phone.ts`), `Overlays.tsx`, `Bell.tsx` (layout), `Bars.tsx`, `TabBars.tsx`, `SessionExtras.tsx`, `AtlasPage.tsx`, `atlas/*Panel.tsx`, `CasesSection.tsx`, `Findings.tsx`, `Pinned.tsx`. Do not leave a second hardcoded TypeScript product (Web-and-Phone W05–W06).

## 4. Inventory gaps to add to the coverage ledger (not in the 466 rows)

- **The 81 actions missing from the CSV palette list:** settings-only toggles (`bell_*` ×13, `claude_usage_*`, `*_default_flags` ×5, `codex_full_access`), `atlas_tab_*` ×8, `atlas_inbox_*` ×3, `tab_1..9`, `session_1..6`, `confirm_pending`, `cancel_pending`, `browser_agent_*`, `restart_without_mods`, `machine_open_page` and `app_inspect`. All are in `ACTIONS` (250) but documented under grouped rows.
- **The 18 non-action menu items:** AppKit natives and Edit key items, plus `settings_tab`.
- **Shortcut and gesture rows:** `SHORTCUTS_EXTRA` (14), drag (tabs, panes, Files, drop-in, drag-out), ⌘-hover link tips, pane divider drag, column resize, drawer resize and pin.
- **Web-only flows:** pairing, Unpair, View here and Take back, browser to browser takeover, Reconnecting and heartbeat, PWA install, Web Push enable, disable and test, Deck inline actions, Next pill and header swipe, composer and Keys toggle, quick-reply bar, Select text, Copy screen, pinch zoom, ↓ Newest, Start Atlas, per-browser filters and text size.
- **Timers, OS events and restore:** 1 Hz panel timer, OS notification click routing, window detach and attach, separate-core quit notice, holder lost and recovered, update bar, hot-reload bars, session and tab restore, closed-tab reopen, focus and IME, stale client after upgrade, and dirty-buffer handoff (no owner defined today).

## 5. #577 regression status, and test and scene selector gaps for Lua inputs

**#577 is fixed upstream** in `8779ebbe` (#617), before this base. `panel_wrap_two_lines` (`src/ui_panel.odin`) was switched to `text_fit` with a rune-boundary guard.

Regression tests are in `src/panel_ui_test.odin`:
- `panel_wrap_two_lines_utf8_issue_577` (line 835): the exact boundary case with `…`, plus a full right-column layout.
- `panel_wrap_two_lines_utf8_property_sweep`: 2-, 3- and 4-byte runes, CJK, emoji, combining marks, invalid UTF-8. It has "sometimes" counters for 6 branches.

**Verified here:**
- Command: `PATH=<nix odin dev-2026-09 store path>/bin:/usr/bin:$PATH python3 tests/unit.py --only panel_wrap_two_lines_utf8_issue_577,panel_wrap_two_lines_utf8_property_sweep --timeout 120`
- Result: **2/2 tests ran, all passed, 0.6 s**. The binary reports `odin version dev-2026-10`, although the store path is named dev-2026-09.
- **Bound:** the hang is caught only by `tests/unit.py`'s per-process wall clock (default 600 s, 120 s here). There is no in-test deadline.
- **Toolchain:** the default `/opt/homebrew/bin/odin` (dev-2026-12) fails before running anything, with `src/core/jobs_handoff_test.odin(1209:19) Code nested too deeply`. CI pins `ODIN_VERSION: dev-2026-09`, so W00 should pin the toolchain in fixture profiles.

**#577 risk for the migration:**
- The fix and test bind to `panel_wrap_two_lines` in Odin, and that function sits in a W14-deleted screen builder (`ui_panel.odin`).
- When Lua `ui.text` or `ui.card` wrapping replaces it, the property sweep has to move with it. That means running the same corpus and widths against the Lua and Odin text-fit path and the web renderer.
- Otherwise deleting `ui_panel.odin` silently drops the protection. Per AGENTS rule 9, delete the old test only once equal fault detection is shown.

**Selector gaps for Lua inputs:**

1. **`tests/scenes.py --changed`, `--area` and `--check-map` only map `src/`, `integrations/`, `tools/` and `tests/scripts/`** (`scenes.py:362, 399`). These selections were verified with `--area`:
   - `ui/stock/sidebar.lua` → 0 scenes, no warning.
   - `examples/mods/git-fetch-all/init.lua` → 0 scenes, no warning.
   - `web/src/app/Phone.tsx` → 0 scenes, no warning.
   - `src/ui/sidebar.lua` → 0 scenes, but it does warn "no scene covers".
   - `src/lua_sandbox/mod_vm.odin` → 0 scenes (`@unit` only).
   - `src/ui_mod_surfaces.odin` and `src/ui_mod_prompt.odin` → only `menus`.

   **No scene names any mod, Lua or mod-host area.** A stock Lua UI package needs scene areas, or a `@lua` special plus `--check-map` coverage for `*.lua` wherever the package lives.
2. **`APP_INPUTS` (`scenes.py:513`) decides when the app rebuilds before scenes.** A Lua UI root outside `src/` and the listed integration paths would not trigger a rebuild, so scenes would run against a stale bundle.
3. **Unit layer:** `tests/unit.py` counts `@(test)` procs only in `src/*.odin` and `src/core/*.odin`. `src/lua_sandbox` tests run as a separate `build.sh test` job that is **skipped when `DECKHAND_CI_MAC_UNIT=1`** (macOS CI), and in CI they only run on the Ubuntu job (`ci.yml:339-354`). Lua component tests need their own counted runner, so a silently skipped Lua test fails like the Odin count check.
4. **CI path lanes (`ci.yml:37-92`):** a `*.lua` path falls through to `native=true`, which also sets web. But a `web/*`-only change does not run native. If shared Lua components live under `web/`, the native and Linux lanes miss them. Put the shared Lua UI outside `web/`, or add a lane rule.
5. **`docs_test.odin` `docs_cover_actions_and_commands`** checks the Odin `ACTIONS`, menu and command tables. Lua-registered actions and components need the same guide-coverage check before W14 removes the Odin tables.
6. **Web tests:** `web/tests/*.test.ts` (24 files) test the Preact implementation. W14 needs contract tests at the component and action level that run against the shared Lua output on both renderers, not snapshots of the Preact output.

## 6. Open decisions for W01 (not decided here)

- **Lua component ID scheme:** §3 proposes `deck.<region>.<component>`.
- **Windowless Lua host and surface transport for web.** Open per START-HERE.
- **Document owner, or a revision-checked transfer, for unsaved editor buffers across native and web.** This blocks web editor parity.
- **Platform-only exceptions need agreement:**
  - CEF browser and annotate, app tabs, the macOS menu bar, Finder reveal and drag-out, account add (keychain).
  - `User_Here` settings: control token, web pair and enable, machines.
- **Whether native gains the Study 06 composer** (D03), or keeps the terminal-first approach while web and phone keep the composer.
