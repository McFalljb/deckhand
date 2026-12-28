# Native review results · before fixes

All 80 groups in the [inventory](native-ui-audit.md) were reviewed, in the same order. This is a baseline assessment, **not** a sign-off on every interaction. The checklist tracks remediation separately. The six files in the partial draft-loss/search patch were excluded: the extra fixtures used an archive of `3044cdaba`, with the same production code as `512d81275`.

## What should change first

1. **Protect decisions and drafts.** A narrow browser pane can present Allow without a filename or lose the question entirely. Settings loses permission targets, a selected agent and the empty-replacement warning. Machines × and Dry Dock navigation can erase work. New Session leaves Start enabled for the old project with a new path pending.
2. **Keep tasks reachable.** Give a narrow work area one pane at a time, as Jobs does, rather than clipping a second pane. Measure the actual area. Keep the selected item, filters, draft, scroll position where possible and a visible return path. Show the rest of long result sets.
3. **Keep labels with their controls.** Notification rows need their event names; tab strips need a reachable last option. Move secondary details/actions to their own line rather than squeezing identities. Fix the Message field crossing its footer.
4. **Align the same action across entry points.** Match labels to the scope, destination, number affected and consequence. Do not remove intentional differences between local and remote actions, search and task submission, or global and per-project settings. Never move protected prompts into panel code.

## Evidence and limits

- **P1** = blocks a task, hides consequential information or risks losing work. **P2** = confusing or inconsistent. **Keep** = no change recommended for the state inspected. **Check** = credible risk needing a specific reproduction, not a confirmed failure.
- Keys refer to local PNGs under `/tmp/deckhand-ui-polish/`: **C** `native/census` (65 narrow-light/wide-dark pairs), **W** `lens-work` (83 frames), **S** `lens-settings` (53 pairs), **A** `lens-admin` (39 pairs), **H** `host` (native test captures and `chrome-*` panels). Append `-light.png` or `-dark.png` to panel keys. Slashes after a shared prefix abbreviate sibling files (e.g. `crew-step/gone` means `crew-step` and `crew-gone`). Native keys take `.png`. **Prior** refers to earlier evidence named in the inventory. Most pairs vary both width and appearance: do not infer a theme-specific bug from one pair. Capture the same state, dimensions and appearance after each fix.
- **T** = test or source evidence, not necessarily visible in a screenshot. Source-only concerns are not physical keypress reproductions. Baseline Bun: 136 Settings, 563 workspace/IDE/dialog, 226 management/gallery, 3 widget/load tests passed. Native: 118 distinct passing test names across the host, kit and surface runs, including three disposable capture tests. Do not add these overlapping runs to the previous suite count.
- The native fixtures used the actual GPUI renderer, synthetic data, a fake browser engine and a fake app. Browser content color and placeholder data are not product findings. No live commands, account changes, job runs, approvals, installs or session restarts were used. Keyboard tests cover specific actions, not a live complete Tab walk. **Not verified:** VoiceOver speech/order, real CEF content and system pickers, Dock/Finder/system notifications, all scroll positions, actual permission or remote operations, all races, all themes on every state. These remain manual release checks, not green checks.

### Interaction evidence

- Native tests exercised protected prompt focus, dismissal, delayed activation, keyboard selection, app comment cancellation and focus return, Inspect UI placement, menu navigation past disabled items, and AppKit menu validation. Kit forms expose a labeled dialog and focus trap (`shells/form.rs`); native protected prompts use `AlertDialog` (`window/src/protected.rs`). The JS tests invoke handlers; they do not prove delivery through macOS.
- Source checks: `modals/machines.js` and `modals/main.js` clear the form on direct dismissal. `overlays/main.js` binds form submit to `start()` independently of `addFolder()`. `modals/projects.js` caps saved sessions at eight. `work/notices.js` and `modals/notifications.js` issue the same bulk drop (`claude.odin`).
- `mods/main.js` confirms changes locally while `settings/tools.js` and `atlas/inbox.js` dispatch directly (`mod_host.odin`). Mod approval is still host-owned. `settings/atlas.js` and `atlas/memory.js` disagree on recall availability; `skills.odin` gates actual recall. `ledger.odin` skips ineligible undo entries. These are source comparisons, not live mutations.

## Window and work area

| # | Surface · evidence | Decision |
|---|---|---|
| 01 | Bridge · live, W `deck-empty`, `bridge-machine` | P2: empty New session can crop in a short Bridge. Preserve colored destinations and provenance. |
| 02 | Bridge menus · W `bridge-new/filter/open/resume/gone/saved/project/machine` | Keep open-only moves and disabled missing Resume. Check Continue on a missing saved conversation with a valid destination. |
| 03 | Session info and prompts · W `bridge-info/loading/error/folder` | Keep long file wrapping, Copy unavailable until ready. Compare retry with Rename. |
| 04 | Unified Search · C `unified`, T `sidebar/main.js::searchDialog` | P1: result count includes inaccessible matches after 30. Show more for each group. |
| 05 | Deck · W `deck`, `deck-empty` | Keep action-oriented empty and attention-first grouping; don't shrink card text just to avoid scrolling. |
| 06 | Workspace and tabs · prior `glowtabs`, T `work.test.ts` | Keep title clipping within each tab, badges, full-title hover and reorder. Test actual constrained width separately from column preference. |
| 07 | Session/pane/tab menus · C `sessionmenu`, `tabmenu` | Keep grouped commands and disabled moves. P2: generic command placeholder gives little clue which menu opened. |
| 08 | Rename · C `rename`, T `work/main.js::rename` | Check repeated submissions during an outstanding answer: generation guard but no visible submitting lock like Bridge. |
| 09 | Hand off · C `handoff` | P2: editor placeholder cuts off. Move instructions outside the editor. Keep local-note vs remote-copy distinction. |
| 10 | App chooser · C `appform` | Keep declared app as named default; ensure the different Run command path stays explicit. |
| 11 | File and Markdown · C `fileform`, `mdform` | Keep matched path, focus, disabled Open and footer order. |
| 12 | Unsent comments · C `comments`, T `work/main.js::unsentComments` | Check default Enter on whole-session close vs tab Send and close. Do not silently make destructive actions default. |
| 13 | Notices · H `chrome-notices`, T `work/notices.js` | P1: Drop removes all held messages, whereas Send now delivers one. Say how many, as Notifications does. |
| 14 | Inspector/rail · prior `inspector2`, live | Keep wrapped tasks/choices and distinct working/waiting colors. Check long document paths and mod content separately. |
| 15 | Action items · C `askanswer`, prior `inspector2` | Keep compact inline vs expanded context. Keyboard and refusal states covered by panel tests; physical focus return needs manual check. |
| 16 | Worker and shell · W `crew`, `crew-step`, `crew-gone`, `shells-compose` | P2: shell detail shows two Send actions. Check composer retention on reorder; keep missing-row explanation. |
| 17 | Status/update · H `chrome-holder/offline/viewed_elsewhere/reconnecting/ready/failed` | P2: blocked restart reason and retry explanation truncate. Primary actions remain visible. Keep connection precedence. |

## Navigation and dialogs

| # | Surface · evidence | Decision |
|---|---|---|
| 18 | Palette · C `palette`, T kit stepping and stale-row tests | Keep shortcut alignment and selected row in view. Batch destructive asks must remain explicit. |
| 19 | Quick Open, folder, held switcher · C `quick`, `folder`, T `ide_palette.test.ts` | Keep distinct search/placeholders. Held switcher release and focus need physical verification. |
| 20 | Setup · C `welcome`, T IDE palette | Check short-window scrolling through setup and embedded install output. Do not actually install to inspect it. |
| 21 | New session · C `new`, W `new-path/none/agy/browser/shell` | P1: typed new path leaves Start for the previous project enabled. Form submit calls Start, not Add. Title gets requested focus even when absent. Verify keyboard delivery. |
| 22 | Projects · C `projects`, W `projects-worktrees/remote/add` | P1: saved count can be 11 while only 8 render; no continuation. Keep offline starts disabled. |
| 23 | Chats · W `chats-list/query` | Keep explicit starts out of search results and missing resumes disabled. Use its Show more pattern for Projects. |
| 24 | Machines · C `machineadd`, W `machines-off/add/page` | P1: dirty fields tracked but × calls end/reset/dismiss. Check inline Cancel, login and page-open exits too. Keep the underlying list and draft on cancellation. Guard against closing unrelated layers. |
| 25 | Fleet · C `fleet` | Keep attention ordering, but distinguish a finished *unread* session from one waiting for a reply. |
| 26 | Notifications · C `notifications`, prior `dialogs2` | Keep waiting actions separate from read/unread. Match Drop all count in Work. |
| 27 | Message · W `message-held/picker/gone` | P1: focused field crosses the held-delivery explanation in both captures. Keep lost-recipient draft and disabled Send. |
| 28 | Usage · W `usage-month/empty`, C `usage` | Keep not reported distinct from zero and failure distinct from refreshing. Test scrolling through model breakdown. |
| 29 | Dock creation · C `dry`, W `dry-template/confirm` | P1: starting from a template or duplicate resets an existing draft without asking. Preserve the green identity. |
| 30 | Dock details · W `dry-existing/add` | P1: partial folder edits lost on switch; alias breaks into individual characters and source becomes “…”. Separate row identity from actions. |

## Settings

| # | Surface · evidence | Decision |
|---|---|---|
| 31 | Appearance · C `appearance`, prior all themes | Keep explicit scope, search-hit highlighting and responsive theme choices. |
| 32 | Layout · C `layout` | Check real saved width vs placeholder when disconnected; don't infer missing settings from an offline fixture. |
| 33 | Storage · C `sessions`, S `folder` | P2: descriptions truncate before Change. Keep folder creation distinct from choosing an existing path. |
| 34 | Editor · S `editor`, `indent` | Keep invalid-config recovery and custom indentation values. |
| 35 | Notifications, keys, updates · S `grid`, `updates`, C `alerts.1` | P1: all four event labels vanish, sound and Download extend past the edge. P2: version becomes “…”, Alerts vs Notifications mismatch. |
| 36 | Harnesses · C `harnesses.*`, S `agent`, `model`, `flags` | Keep distinct readiness, concealed launch options and per-harness differences. |
| 37 | Accounts · S `accounts`, `add`, `rename`, `remove`, `start`, `agy` | P2: Antigravity method partly below viewport. Preserve unavailable-account/dependency context and verify scroll-to-error. |
| 38 | Setup rules · S `rules`, `overlay` | Keep proposed vs installed distinction. Actual approval and rollback excluded. |
| 39 | Instructions · C `instructions`, S `preview`, `adopt`, `replace` | P1: Save visible but empty replacement warning below fold. Put warning before the editor. P2: precedence labels truncate. |
| 40 | Library · S `lib`, `why`, `empty`, `nomatch`, `place`, `defaults`, `lock`, `check` | P2: scope count collapses to “…”, managed-only explanation truncates, check result points to nonexistent project chooser in By tool. |
| 41 | Skills/prompts · S `share`, `check`, C `tools` | Keep conditional scope checks. Retest project context and trust warnings with no actual adoption. |
| 42 | Servers/extensions · C `tools.1`, `tools.2` | Keep external ownership explicit. Check copied instructions and long installed names on a real configuration. |
| 43 | Profiles · S `profile` | Check below-fold fields and focus after validation; editor visible, no actual model changes. |
| 44 | Mods settings · C `tools.4`, T `settings/tools.js` | P1: direct Turn off and Go back a version bypass the Mods page's prompt. Core commands act immediately; align without weakening host approval. |
| 45 | Setups · S `setup`, `sync` | Keep blocked preview vs pending/missing sync distinct. |
| 46 | Project · S `project`, `overrides`, `projectform`, `files`, `linked`, `missing`, `create` | P2: unavailable account explanation partially below fold. Keep inheritance and project identity visible. |
| 47 | Project Tools · S `dock`, `chat`, C `project_tools` | P1: selected Plugins or MCP servers can be outside the strip. Make all categories reachable, including counts. |
| 48 | Atlas & Jobs · C `atlas`, `atlas.1`, `atlas.2` | P2: Settings recall control lacks the learning-off guard documented in Guide and present in Memory. Preserve stored preference. |
| 49 | Safety · S `script`, `grantlast`, `grant`, `access`, `history`, `mixed` | P1: action classes truncate next to Never ask, selected Copilot runs off edge and Undo history clips. Preserve complete labels before interaction. |
| 50 | Web · S `pair`, `expired`, `revoke`, C `web.1` | Keep expiry and device-specific revoke confirmation. P2: narrow explanation truncates. No actual pairing. |
| 51 | Shared forms · S `search`, `dirty`, `markdown`, `held`, T kit overlay tests | Keep dirty and held states distinct; verify each consequential warning above the fold or near Save. |

## Atlas and management

| # | Surface · evidence | Decision |
|---|---|---|
| 52 | Atlas chat · H `chrome-home` | P1: extra chat actions fall off the right edge. Keep common tab positions where space permits. |
| 53 | Inbox · A `inbox`, `inboxfiles` | P1: fixed rail crushes proposal/Undo. Reject immediately disables a mod. P2: Open in Mods actually opens Settings. |
| 54 | Memory · A `memzero`, `memone`, `memmany`, `memtimeline` | P1: detail and Read around squeezed out. P2: results say conversations and notes for skill/timeline scopes. |
| 55 | Activity · A `log`, `logadopt`, `logdismiss`, `logundo`, `inventory` | P1: clipped details. Check Compare tools route (fixture lands on Projects) and qualify “Every change” where undo skips entries. |
| 56 | Jobs · prior plus A `jobmissing`, `jobbroken`, `jobdupe` | Keep compact Back and read-only remote/recovery behavior. Do not make ambiguous IDs actionable. |
| 57 | Run details · A `jobdeep`, `jobruns` | Check horizontal access to later columns. Output, per-step results, truncation and unavailable sessions remain distinct. |
| 58 | Job editor · prior plus A `jobstale`, `jobsaving` | Keep separate stale-reload and unsaved-in-flight outcomes; deletion remains host-owned. |
| 59 | Services · A `svclog`, `svcerror`, `svcdenied` | P1: narrow detail actions leave the pane; keep logs and failure recovery reachable. |
| 60 | Service forms · C `servicesnew`, `servicesdelete`, A `svcchange` | P1: Review change clips, save refusal below first viewport. Keep explicit approval copy and separate delete confirmation. |
| 61 | Mods · A `modpending`, `modpause`, `modpane`, `modarchive`, `moderror`, `modblame`, `modreject`, `moddisable`, `modrevert` | P1: badge/action overlap, unusable detail. P2: update copy says approved version runs even when all mods paused. |

## IDE, native host and OS

| # | Surface · evidence | Decision |
|---|---|---|
| 62 | IDE · prior plus W `ide-branch` | P1: actual width can be smaller than saved 300px, so Search still clips. Use measured width. |
| 63 | Explorer · prior, T `ide_palette.test.ts` | Keep pointer menu vs searchable command palette distinction. Manual check for file drops, multi-selection and VoiceOver. |
| 64 | File conflicts · W `ide-clash/move/rename` | Keep non-destructive default and separate Save and move vs Save and rename. |
| 65 | History/Search · prior `ide2`, T `ide_palette.test.ts` | Check focus after stale/partial replace and return from commit diff in a real repository. No real Git changes. |
| 66 | Git · W `ide-menu/branch/merged/git/conflict/abort/busy/progress/apart/unsaved/in_the_way/would_lose/sign_in` | Keep branch validation, refusal-specific recovery and protected defaults. Check Enter on diverged Merge vs Rebase. |
| 67 | Shell · prior, H `chrome-*`, T offline/dimming | Keep inactive pane vs disconnected state distinct. Check transient toasts alongside stacked warnings. |
| 68 | Protected prompts · H `host-00/01/02/04`, T protected tests | Keep caller badges, focus trap, delayed arming, text and picker input. P2: placeholder and caret vertically misaligned. |
| 69 | Quit/rollback · H `host-03/05/06/07/08/09` | P2: Close Window and Stop All Sessions and Quit share danger fill despite different consequences. Preserve safe first focus, warnings and all actions. |
| 70 | Inspect UI · H `inspect-bar/hover/draft`, T region/toolbar | Keep draft beside selection, reduced toolbar actions while writing and Escape ordering. |
| 71 | Editor · H `editor-narrow/more/find/recovery/discard`, T editor views | Keep tools ahead of path and two-stage recovery discard. Check invalid Go to line feedback. Fixture's zero timestamp is not a product date finding. |
| 72 | Diff · H `editor-gutter`, `editor-diff-Split/Unified`, T hunk navigation | Keep line alignment, file counts, +/- markers and gutter context. Check large blame popover separately. |
| 73 | Preview · H `editor-markdown/image`, T preview and zoom | Keep links, tables, fit/zoom. Check blank loading state before large images arrive. |
| 74 | Terminal · H `cells`, `cursor`, `composition`, `link`, `search`, T terminal view | Keep grid, selection, IME and target tip. Check jump-down semantics; zero-match arrows differ from editor. |
| 75 | Browser · H `browser-plain/menu/find/off-{320,900}`, `upload-260-11` | P1: More can disappear at 320, takeover actions at 260. No matches disappears while navigation arrows remain. Preserve access to stop/takeover. |
| 76 | Browser asks · H `browser-question/permission/download/blocked-{320,900}`, `upload-260-*` | P1: 320px prompt loses question, OK and part of Cancel. Long origin pushes permission controls out. Download can show Allow without filename. Use upload's wrapping approach; retain origin, request and controls. |
| 77 | App · H `app-plain/hover/comment/crash`, T crash/hang/slow-start | Keep last frame dimmed and Log/Restart. P2: comment target becomes “Comment on s…”. |
| 78 | Gallery · A `kitplain`, `kitmodal`, `kitsheet`, `kitworking`, `kitheld`, `kittree`, `kitconfirm`, `kitpalette` | P2: toolbar actions clip. Example Edit opens Create and sample Delete says history is lost, unlike Jobs. Fix specimens, not product semantics. |
| 79 | Kit · T focus, dirty escape, held, selection, table and menu keys | Check announced menu roles, checked/disabled states and resize grips. Menu items have labels, but menu card uses Dialog; palette exposes selection. No VoiceOver claim. |
| 80 | AppKit · T `the_native_menu_bar_follows_the_state` and focused menu bindings | Keep native validation and shortcut precedence. System UI appearance, notification replies and Finder handoff need human verification. |
