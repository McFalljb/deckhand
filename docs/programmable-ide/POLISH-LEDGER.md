# Wave 4 · Polish inventory

**Baseline `22b8e9a7`** plus an isolated scene-only selector hook. [Capture instructions](../../tools/polish-capture/README.md) · [Plan and F1–F8](POLISH-PLAN.md#wave-4--design-system-and-whole-product-polish-same-release).

`~/Documents/Deckhand-UX-Review/polish-report/before/manifest.json` indexes 172 native, 330 desktop web and 60 phone PNGs. Find a row by its screen prefix: `platform/screen__theme-mode__size.png`. The matrix uses Study 06 dark and light plus Ghostty, Graphite and Warm pairs on the busy desk, widened agent Inspector, account list, launch picker and phone session. Desktop includes 900×600 pressure and enlarged text; phones include landscape, safe areas and a smaller keyboard viewport.

Platform columns: **●** captured, **○** inventory only, **—** not applicable. For files, marks refer to their visible surfaces, not execution coverage. The screen table is exact by filename. **Not pictured** means no visual conclusion. The lane fills Inspected / Improved / Verified after its own review, edits and verification; P0 deliberately leaves all three blank. F-numbers identify audit follow-ups, not proof of click behavior. See the capture README for simulated authority, inactive processes and platform differences.

## Twenty baseline problems to address first

1. `worker` — Pause Reviewer and Stop… promise different operations from the phone behavior described in F1.
2. `shell-detail` — Running has a blank log and no explanation.
3. `expanded` — a waiting reviewer counts toward “2 running”.
4. `crew` / `worker` — Reviewer is labelled Working in both places.
5. `session-tools` — New tab overlaps the tab labels in both orientations.
6. `questions` — landscape initially shows Needs you without the question itself.
7. `handoff` — the floating browser control covers part of Take Back in portrait.
8. `disconnected` — Reconnecting covers the session title.
9. `keyboard` — the reduced landscape viewport leaves almost no terminal output.
10. `desk-busy` — at 900×600 the native terminal overlaps Inspector content; web loses the right edge.
11. `bridge-filter` — some waiting rows remain among the Working results; their explanation is near the clipped edge.
12. `navigator` — four stacked attention counters consume scarce vertical space above search.
13. `inspector-shell` — the heading identifies pi, not the selected shell or an explicit session fallback.
14. `inspector-job` — accented Stop has a pause glyph beside Pause.
15. `settings` — every name repeats in a rename field; the real default is hard to distinguish from the account named Default.
16. `empty` / `welcome` — New chat is prominent, New session is indirect and multiple surfaces repeat the empty state.
17. `picker` — Start precedes the harness, accounts and persistent setup controls.
18. `launch-flags` / `dry-dock-create` — footer actions fall below the first visible dialog area at 1024×700 on web.
19. `ide` — desktop web presents two filename rows and two Save controls.
20. `changes` — the Inspector reports no selected file while cart.ts is selected in Changes.

## Source inventory · ui/deckhand (all except root in components/)

| File or surface | Native | Web | Phone | Inspected | Improved | Verified | Owner | Audit | BEFORE observation / evidence |
|---|:---:|:---:|:---:|:---:|:---:|:---:|---|---|---|
| `root.lua` | ● | ● | ● | | | | Foundation | F7 | 900×600 native: terminal extends over the left side of Inspector content. Web clips its far edge instead. |
| `agent_access.lua` | ● | ● | ○ | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | Agent Access: actions sit far to the right of the grant name; the suspended reason occupies a single red line. **After:** Grant actions stay with their owner; suspension explains what still works. |
| `answer.lua` | ● | ● | ● | | | | P-Launch | F2 | Answer choices are short, left-sized buttons on Mac versus full-width rows on web. Phone repeats host guidance. |
| `atlas.lua` | ● | ● | ○ | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | Inbox repeats the same strong Review change fill on every proposal; Memory switches to a dense strip of tiny filters. **After:** Neutral review actions; collapsible Memory filters and summary-first history. |
| `bridge.lua` | ● | ● | ● | ✓ | ✓ | ✓ desktop, phone previews; integration pending | P-Desk | F5 | Four counters form a vertical stack between New and search on phone; on web the counters split over two rows. **After:** A fixed Fleet summary with Next replaces the counter stack. Bridge actions collect utilities at narrow widths. |
| `changes.lua` | ● | ● | ○ | | | | P-IDE | — | Changes toolbar spans Explorer and editor. Branch, filters, file actions and commit consume most of the upper workspace. |
| `chats.lua` | ● | ● | ○ | ✓ | ✓ Web, phone; final native pending | ✓ | P-Launch | — | One result leaves an isolated Open and ellipsis far from its name; the bottom path competes with New chat. **After:** Simplified single-harness lists; open or resume beside harness, named menus and separate chat launch. |
| `deck.lua` | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Open-session overview without a selected canvas not pictured. Compare the card grouping with the filtered Bridge. **After:** Cards group by attention and activity; actions name the session and share the Bridge menu. |
| `dry_dock_create.lua` | ● | ● | ○ | ✓ | ✓ Web, phone; final native pending | ✓ | P-Launch | — | The project list and empty dock pane dwarf the footer. In the short web window the footer is outside the initial view. **After:** One-session explanation, scrollable folder setup and review, persistent actions; compact host handoff. |
| `dry_dock_reopen.lua` | ● | ● | ● | ✓ | ✓ | ✓ existing mounts | P-Launch | — | The compact navigator devotes a line to Dry Docks above search while sessions scroll sideways. **After:** Anchor shortcut supports touch and omits zero counts. Compact mount moves in P-Desk. |
| `dry_dock_workspace.lua` | ○ | ○ | ○ | ✓ | ✓ | ✓ desktop and compact Lua tests | P-Pages | — | In-workspace resource actions not pictured. The list sidebar has a muted More options entry under Tools. **After:** Labeled fields and method-specific live-write warnings; mounts no longer look selected. |
| `edit_ui.lua` | ● | ● | ○ | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | The long provider list repeats small adjacent source and copy actions; similarly prefixed names scan alike. **After:** One expanded component shows source, copy and restore controls. |
| `fleet.lua` | ● | ● | ○ | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | F5 | Machine rows and items requiring attention share the same narrow dialog; status, Reconnect and Open crowd the right edge. **After:** Status beside session count; Open and Reconnect no longer compete. |
| `handoff.lua` | ● | ○ | ○ | ✓ | ✓ | ✓ native preview | P-Inspector | F3 | The native takeover notice runs above the normal title, while the offline example retains active-looking session controls. **After:** Names the viewing device and explains that drafts stay local. |
| `ide.lua` | ● | ● | ○ | | | | P-IDE | — | Filename and Save controls repeat above the web buffer; the 1024px editor needs a horizontal scrollbar. |
| `inspector.lua` | ● | ● | ● | ✓ | ✓ | ✓ native proof, web and phone previews | P-Inspector | F2 F3 F4 | The shell Inspector still leads with pi. Job Stop uses the accent fill and pause bars; separate Pause is quieter. **After:** Pinned tab details separate activity from process state. Elided panel text keeps folds inside the rail. Job controls belong to P-Pages. |
| `instructions.lua` | ● | ● | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Files, harness additions and delivery preview use several heading levels above the fold. The web view shows repeated Edit here affordances below host guidance. → File scope and harness choices lead to a delivery preview; web shows one host note. |
| `job_sheet.lua` | ● | ● | ○ | ✓ | ✓ | ✓ native and web previews; scene rerun pending | P-Pages | F4 | New job shows owner, schedule presets, cron field and model before the actual steps. Instructions start at the scroll boundary. **After:** Name and steps first; custom cron disclosed on demand. Existing jobs show current state. |
| `jobs.lua` | ● | ● | ○ | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | F4 | Blue information panel dominates the run list; several small actions line up beside each schedule. **After:** Stop run targets execution; Pause job blocks future starts including later steps. Both states can coexist. |
| `location.lua` | ● | ● | ○ | ✓ | ✓ | ✓ native, web previews | P-Desk | F3 | Location is repeated at the foot of the desktop beside a right-aligned Connected label; narrow windows lose context first. **After:** The status row keeps the machine, not another project title. Applied settings pairs facts and sources. |
| `navigation.lua` | ● | ● | ○ | ✓ | ✓ | ✓ web; final native pending | P-Desk | F5 | The busy native session list pushes global destinations below the window; desktop web keeps a dense footer stack. **After:** Destinations sit outside the session scroll. Narrow widths retain Projects, Chats and Settings and move utilities into Bridge actions. |
| `notifications.lua` | ● | ● | ○ | ✓ | ✓ | ✓ native, web previews | P-Desk | — | A single unread event takes a full selected row, with Open, Mark all read and Clear in close proximity. **After:** Unread text replaces selection fill. Open and mark-read are per notification; bulk actions live in a separate menu. |
| `palette.lua` | ● | ● | ○ | ✓ | ✓ Web, phone; final native pending | ✓ | P-Launch | — | Several rows start with the same session title; project and machine are smaller than the repeated name. **After:** Two-line session results include project and machine; Open and Resume distinguish destinations. |
| `picker.lua` | ● | ● | ○ | ✓ | ✓ Web, phone; final native pending | ✓ layout | P-Launch | F8 | Start in Harbor precedes the harness, two rows of account choices and Apply setup to project. **After:** Machine and path precede harness, account and extra flags. Setup has an independent action. |
| `project_search.lua` | ● | ● | ○ | ✓ | ✓ Web, phone; final native pending | ✓ | P-Launch | — | Match count is in the quietest text directly above the similarly styled file-and-line metadata. **After:** Prominent live count, selected first match and file:line under each result. |
| `project_settings.lua` | ● | ● | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F8 | Repeated Edit labels form a second column. The filled project summary looks like an active choice. → Plain project heading with named, scoped destinations instead of repeated Edit buttons. |
| `projects.lua` | ● | ● | ○ | ✓ | ✓ Web, phone; final native pending | ✓ layout | P-Launch | F8 | Two Harbor projects differ by muted machine captions. The footer packs project actions and chat navigation into one line. **After:** Grouped actions above the library; named machine in New, explicit Add and Save buttons. |
| `session_actions.lua` | — | — | ● | ✓ | ✓ | ✓ phone previews | P-Inspector | F5 | Phone navigator packs Machines, Sort, Hidden and the ellipsis directly beneath five filters. **After:** Waiting and Pinned move under Filters, leaving search and sort available. |
| `settings.lua` | ● | ● | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F6 | Account names repeat in inputs; Studio’s default control is easy to confuse with the separate account called Default. → Read-only rows before edit, checked default, one row menu and one error-preserving draft. |
| `settings_crew.lua` | ● | ● | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | The focused profile has a slug, scope, state, model and edit actions; the second profile is reduced to a narrow strip. → Profile summaries stay readable; model, clone and archive open only on request. |
| `settings_overlays.lua` | ● | ● | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Save as new overlay, Approve and Reject share a row below two empty command fields. → Submitted values stay distinct from editable copies; a successful save returns to review. |
| `settings_skills.lua` | ● | ● | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | The blank creation form comes before the installed review skill. Sharing, enable and removal are squeezed onto its action row. → Installed skills come first; creation, sharing and removal use separate controls. |
| `setup.lua` | ● | ○ | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F7 | First run offers four steps and a Finish action together; Skip sits alone at the lower left. → Main folder first; optional choices, account actions and guarded agent setup stay available. |
| `sidebar.lua` | ● | ● | ● | ✓ | ✓ | ✓ desktop, phone previews; integration pending | P-Desk | F5 | At 900px the native filter strip ends mid-control. On the phone, truncated machine-prefixed sessions run sideways. **After:** Two filter rows, measured label elision and a single vertical list with named row actions. Native 900 split clamp awaits integration check. |
| `tab_strip.lua` | ● | ● | ● | | | | P-IDE | F3 | Desktop tab state competes with the separate mode selector. In phone session-tools New tab collides with the first tab. |
| `templates.lua` | ● | ● | ○ | ✓ | ✓ | ✓ | P-Launch | F8 | Live, pinned revision, override status and sync actions are a compact block at the right of each template. **After:** Separated project facts, revision, link state, overrides, preview and actions. |
| `tool_editor.lua` | ● | — | — | ✓ | ✓ | ✓ native preview | P-Pages | — | Failed skill read leaves the page almost empty; its single red line has no nearby reload button. **After:** Retry targets the same file, with the last successful read shown read-only. |
| `tools.lua` | ● | ● | ○ | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | Tool library stacks filters and state labels above a master/detail split. The overview gives its explanatory banner the selection color. **After:** Search-first toolbar, labeled workspace totals, activation in tool details. |
| `update_bar.lua` | ● | ● | ○ | ✓ | ✓ | ✓ native, web previews | P-Desk | — | Three small update actions sit on an extra line above the project title, outside the active work hierarchy. **After:** The version sits beside the actions; only actions that apply to the current phase appear. |
| `usage.lua` | ● | ● | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Time range totals and the current window bar use different units in the same compact card. → Period totals and costs are separate from account limits, reset times and failures. |
| `welcome.lua` | ● | ● | ○ | ✓ | ✓ | ✓ web; final native pending | P-Desk | F7 | No session, empty usage and a welcome card appear together. New chat is the only filled action and New… hides the project route. **After:** Skipper and one New session primary action, secondary folder and chat routes, and recent work replace the competing empty states. |
| `work.lua` | ● | ● | ● | ✓ | ✓ | ✓ desktop, phone previews; integration pending | P-Desk | F3 | Context, a sidebar glyph on the work row and another in the Inspector header compete for the same area. **After:** Project modes have a quiet selection, tabs an underline. Inspector opens in a trailing sheet below wide; Context behavior belongs to P-Inspector. |

## Source inventory · web/src

| File or surface | Native | Web | Phone | Inspected | Improved | Verified | Owner | Audit | BEFORE observation / evidence |
|---|:---:|:---:|:---:|:---:|:---:|:---:|---|---|---|
| `app/App.tsx` | — | ● | ● | | | | Foundation | — | Reconnecting overlaps the session title. The floating browser button covers part of Take Back in portrait. |
| `app/atlas_wire.gen.ts` | — | ○ | ○ | | | | Foundation | — | Generated definitions; no independent visual surface. |
| `app/ctx.ts` | — | ● | ● | | | | Foundation | — | Shared overlay state; see handoff. No separate visual attribution. |
| `app/icons.tsx` | — | ● | ● | | | | Foundation | — | The browser glyph floats over the lower-left edge of the reduced landscape composer. |
| `app/nav.ts` | — | ○ | ○ | ✓ | No change needed | ✓ web tests | P-Desk | — | Notification routing is not established by a still image. **After:** No route change needed. Web tests verify notification destinations wait for control and are consumed once. |
| `app/Term.tsx` | — | ● | ● | ✓ | ✓ capture fixture | ✓ web, phone previews | P-Desk | — | Portrait cuts the right side of long terminal lines; the reduced landscape keyboard leaves almost no output visible. **After:** Capture link now acknowledges measured grid resizes so long lines wrap; no change to Term.tsx. Landscape keyboard height remains constrained. |
| `uitree/doc.ts` | — | ● | ○ | | | | P-IDE | — | The refused edit leaves the typed line in place; a long inline error competes with the editor toolbar. |
| `uitree/Host.tsx` | — | ● | ● | ✓ | ✓ | ✓ web and phone previews | P-Inspector | F1 F3 | In phone handoff the page button overlaps the banner action. Narrow session names are cut even before the question count. **After:** The session name wraps and the device button clears Take Back. |
| `uitree/inspector.ts` | — | — | ● | ✓ | ✓ | ✓ phone tests | P-Inspector | F2 | The waiting Reviewer contributes to “2 running” beside a working Researcher. **After:** Counts only confirmed activity; waiting overrides working. |
| `uitree/InspectUI.tsx` | — | ● | ○ | | | | P-IDE | — | The comment destination and review controls cover the normal navigation heading. |
| `uitree/markdown.ts` | — | ○ | ○ | | | | P-IDE | — | No independent markdown preview in this matrix. |
| `uitree/PhoneInspector.tsx` | — | — | ● | ✓ | ✓ | ✓ phone previews and tests | P-Inspector | F1 F2 | Reviewer offers Pause and Stop…; the running shell shows an empty output bar. Worker detail says Working for a waiting reviewer. **After:** Worker controls reflect capabilities; the shell links to terminal output. |
| `uitree/Renderer.tsx` | — | ● | ● | | | | Foundation | — | At 1024×700 the launch footer and Dry Dock confirmation are below the first visible dialog area. |
| `uitree/store.ts` | — | ● | ● | | | | Foundation | — | Tree state only. Reconnect keeps the last good tree, but its controls still look available. |
| `uitree/Surfaces.tsx` | — | ● | ● | | | | Foundation | — | Long terminal lines crop on the phone; compare the separate editor scrollbar on desktop. |
| `uitree/tokens.ts` | — | ● | ● | | | | Foundation | — | Warm terminal colors change on phone but the Inspector and composer keep the blue Study 06 treatment. |
| `uitree/types.ts` | — | ● | ● | | | | Foundation | — | Wire types; no independent visual attribution. |
| `uitree/uitree.css` | — | ● | ● | | | | Foundation | — | In session-tools the New tab label crosses other tab text in both orientations. |
| `uitree/WebEditor.tsx` | — | ● | ○ | | | | P-IDE | — | Keep open, Outline and Save sit above a second editor title, Find and Save. |

## Captured screens, dialogs and states · manifest keys

| File or surface | Native | Web | Phone | Inspected | Improved | Verified | Owner | Audit | BEFORE observation / evidence |
|---|:---:|:---:|:---:|:---:|:---:|:---:|---|---|---|
| `desk-busy` | ● | ● | — | ✓ | ✓ | ✓ web; final native pending | P-Desk | F5 | Native: Pinned entries recur in the Recent and machine sections. On both 900px windows the question card loses width at the right edge. **After:** Each session occupies one group. Medium and narrow keep the Inspector off the canvas until opened. Recheck native 900 after split clamping. |
| `desk-quiet` | ● | ● | — | ✓ | ✓ | ✓ native, web previews | P-Desk | F7 | Most of the right rail is empty between Context and No usage reported, even with one shell. **After:** Medium keeps the terminal wide; the saved wide rail remains available. Inspector content is tracked by P-Inspector. |
| `welcome` | ● | ● | — | ✓ | ✓ | ✓ web; final native pending | P-Desk | F7 | The center offers the same generic card despite recent projects being available in the Bridge. **After:** Recent work uses actual saved sessions and the selected local project. New session opens the project chooser. |
| `first-run` | ● | — | — | ✓ N | ✓ N | ✓ N | P-Settings | F7 | Setup floats over a fully populated set of inactive navigation and layout controls, including another start surface. → Folder choice precedes optional checks. Inactive navigation is addressed separately by P-Desk. |
| `empty` | ● | ● | — | ✓ | ✓ | ✓ web; final native pending | P-Desk | F7 | A zero session count, no-session strip and empty usage footer surround the welcome action buttons. **After:** One welcome card and no Inspector, no empty tab strip or unused status footer. Folder availability names the host. |
| `bridge-search` | ● | ● | — | ✓ | ✓ | ✓ native, web previews | P-Desk | F5 | A checkout search retains unrelated waiting rows. The “kept in view” explanation follows a long project name that may be clipped. **After:** Waiting no longer escapes a query; matching history excludes already open sessions. |
| `bridge-filter` | ● | ● | — | ✓ | ✓ | ✓ native, web previews | P-Desk | F5 | Waiting rows stay visible under Working, while active filtering and queued attention both depend on small color changes. **After:** Working excludes unrelated waits. The Fleet summary remains independent of the selected filter. |
| `bridge-empty` | ● | ● | — | ✓ | ✓ | ✓ native, web previews | P-Desk | F5 | The query has no matching session, yet machine groups and project controls still fill the results area. **After:** No matches replaces empty machine groups and provides Clear filters. |
| `offline` | ● | ● | — | ✓ | ✓ | ✓ native, web previews | P-Desk | — | Field laptop is marked offline in the thin top strip; Take Back sits against the opposite edge. **After:** Offline session rows show state and machine. The handoff strip and Take back layout are a separate surface. |
| `handoff` | ● | ● | ● | ✓ | ✓ | ✓ native, web and phone previews | P-Inspector | F3 | Studio phone is named on native. In the compact web view the device button sits over Take Back. **After:** Take Back has its own space beside a local-draft reminder. |
| `inspector-agent` | ● | ● | — | ✓ | ✓ | ✓ native and web previews; sheet in web | P-Inspector | F3 | Even in the wide Inspector the header reads pi plus activity; there is no prominent model beside the heading. **After:** Pinned harness and model above separate activity and process labels. |
| `inspector-shell` | ● | ● | — | ✓ | ✓ | ✓ native and web previews; sheet in web | P-Inspector | F3 | The selected shell is obvious in the strip but the Inspector still identifies pi without saying this is session context. **After:** Names the shell and labels shared content as session panels. |
| `inspector-crew` | ● | ● | — | ✓ | ✓ | ✓ native and web previews; sheet in web | P-Inspector | F2 | Five workers with very different statuses share the same rows of pause, stop and reply controls. Status is quieter than the name. **After:** Five compact task and status rows; select one to see its controls. |
| `answer` | ● | ● | — | | | | P-Launch | F2 | Disabled Submit retains a primary fill on native. In the light theme its emphasis rivals the available answers. |
| `inspect-ui` | ● | ● | — | | | | P-IDE | — | The small review toolbar occupies the existing title-bar space. On Mac the traffic-light area crowds the destination text. |
| `context-menu` | ● | ● | — | | | | P-IDE | — | Web places the session menu against the window’s upper-left corner rather than alongside the selected row; Mac opens it below the row. |
| `tab-menu` | ● | ● | — | | | | P-IDE | — | Split and Move actions are adjacent to the muted unavailable choices, with Close immediately below. |
| `update-bar` | ● | ● | — | ✓ | ✓ | ✓ native, web previews | P-Desk | — | The available version and update actions are far apart on the extra strip, with a second machine/status row directly underneath. **After:** Version and actions are grouped; skip names the version scope and later remains separate. |
| `large-text` | ● | ● | — | | | | Foundation | F5 | The native filter strip drops more of its trailing controls; larger browser terminal text clips mid-word at 1024. |
| `dry-docks` | ● | ● | — | | | | P-Pages | — | Teal summary and selected dock share the same fill. The empty folder count sits well away in the detail rail. |
| `tools` | ● | ● | — | ✓ | ✓ | ✓ native, web previews; compact via project tabs | P-Pages | — | The matrix uses tiny centered dashes over a large blank area, while the summary above it uses strong blue. **After:** Enabled totals with wrapped counts by kind, no dash matrix or blue summary. |
| `jobs` | ● | ● | — | ✓ | ✓ | ✓ native, web previews; compact via project tabs | P-Pages | F4 | Running and Paused appear at opposite ends from their job names. Pause all sits alone at the very bottom. **After:** Neutral metrics, host-scoped Pause all jobs and name-adjacent state badges. |
| `job-sheet` | ● | ● | — | ✓ | ✓ | ✓ native and web previews; scene rerun pending | P-Pages | F4 | On a short window most fields require scrolling; owner chips, presets and model options have nearly identical visual weight. **After:** Name and steps precede schedule, ownership, run folder and model. |
| `inspector-job` | ● | ● | — | ✓ | ✓ | ✓ native and web previews; square on rebased web | P-Pages | F4 | Pause bars on the filled Stop button directly beside Pause fail to distinguish a run from its recurrence. **After:** Danger Stop run uses stop, not pause; Pause job explains the next-step guard. |
| `project-jobs` | ● | ● | — | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | F4 | Run now, Enable, Edit, Open note, Reassign and Delete share a dense inline row on Mac. Web wraps controls under the row. **After:** Run actions stay visible; expand the job name for history and management. |
| `project-settings` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F8 | A prominent blue banner precedes repeated default rows whose Edit controls do not themselves show shared versus local scope. → Shared defaults and local exceptions are named; the summary no longer looks selected. |
| `project-tools` | ● | ● | — | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | Mode bar, scope, category, harness and status filters occupy several levels before the first tool detail. **After:** Project context above list and detail; harness filters disclosed on demand. |
| `ide` | ● | ● | — | | | | P-IDE | — | The project title, Preview tab, filename and editor toolbar create four lines of chrome before the code. |
| `changes` | ● | ● | — | | | | P-IDE | — | The active Changes tab still says No file selected in the Document Inspector despite the highlighted cart.ts row. |
| `loading` | ● | ● | — | | | | P-IDE | — | Checking changes is a short line above the list. Web also shows Loading diff in the otherwise blank editor. |
| `new` | ● | ● | — | ✓ | ✓ | ✓ | P-Launch | F8 | New session in Harbor and New session in… are consecutive choices, without a machine in the shortcut label. **After:** Shortcut shows its machine; Choose a project… distinguishes the chooser. |
| `launch-flags` | ● | ● | — | ✓ | ✓ Web, phone; final native pending | ✓ | P-Launch | F8 | Flags are below the start action and below the persistent project setup choice. At 700px web height the bottom rail is cropped. **After:** Flags precede Cancel and the named start button. Idle flags no longer intercept desk clicks. |
| `picker` | ● | ● | — | ✓ | ✓ Web, phone; final native pending | ✓ layout | P-Launch | F8 | Two Harbor destinations; the Start label does not identify the machine. Eight account names wrap underneath it. **After:** Machine in same-name rows and Start; separate setup action. Paths request measured middle elision via kit.list_row. |
| `projects` | ● | ● | — | ✓ | ✓ Web, phone; final native pending | ✓ layout | P-Launch | F8 | Long names end in ellipses; status appears in small secondary text. The bottom rail mixes host-only actions with chat shortcuts. **After:** File actions and chat navigation separated in the top toolbar. Selected path is available in detail. |
| `chats` | ● | ● | — | ✓ | ✓ Web, phone; final native pending | ✓ | P-Launch | — | A single chat still gets two filter rows and a path footer; entry-level Open is less prominent than New chat. **After:** Removed redundant filter row; moved path to search area. New chat has its own action rail. |
| `palette` | ● | ● | — | ✓ | ✓ Web, phone; final native pending | ✓ | P-Launch | — | Duplicate session names from different projects dominate the list; distinguishing metadata is faint and small. **After:** Repeated titles show project and machine at body size, plus Open or Resume. |
| `project-search` | ● | ● | — | ✓ | ✓ Web, phone; final native pending | ✓ | P-Launch | — | The search field dwarfs the single matching line and the smaller cart.ts:4 location. **After:** Strong match count and selected result show what Enter opens. |
| `dry-dock-create` | ● | ● | — | ✓ | ✓ Web, phone; final native pending | ✓ | P-Launch | — | The selected Projects tab and empty Inside this dock column sit above a large empty body. The short web view loses the action rail. **After:** Folder choices scroll separately from Cancel and Review setup, including at 1024×700. |
| `atlas` | ● | ● | — | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | The violet context ends at the header; below it the terminal looks like the normal session workspace. **After:** Violet header and tab strip identify Atlas above its real terminal. |
| `atlas-inbox` | ● | ● | — | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | Every proposal has a filled Review change button; three identical calls to action compete with the selected Inbox tab. **After:** Review is a disclosure; primary only for an expanded approval. |
| `atlas-memory` | ● | ● | — | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | Memory toggles, a warning, search, tier and kind filters precede a short two-record list. The long retention note is faint. **After:** Filters reveal tier and kind. Retention is legible, with unknowns explicit. |
| `ships-log` | ● | ● | — | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | History filters, timestamps, actor and action tags and Undo compete within each short log entry. **After:** Summary first, then provenance and separate undo actions. |
| `usage` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | A very small dialog combines daily totals, cost and plan window use; the plan reset caption is hard to read. → Range cards compare totals; account cards label the provider, read state and plan windows. |
| `fleet` | ● | ● | — | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | Reconnect appears beside an online machine. The attention section repeats compact status pills and Peek/Open actions. **After:** Online machines offer Open when possible; Reconnect stays with disconnected machines. |
| `settings` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F6 | The entire account card is highlighted on Mac. Each Rename field repeats the preceding label, and the name Default precedes the actual default Studio. → Default is a checked status, not a button or name convention. Row actions open one editor. |
| `notifications` | ● | ● | — | ✓ | ✓ | ✓ native, web previews | P-Desk | — | The unread row gets a full selection fill; the link state text under it is much smaller than the heading. **After:** Rows pair read state with destination. Bulk actions use the overflow menu; Web Push status is secondary. |
| `setup` | ● | — | — | ✓ N | ✓ N | ✓ N | P-Settings | F7 | The installed-agent list, folder picker, setup tabs and Finish all fit inside one small card surrounded by dimmed work. → More options reveals Chats, Accounts and Layout. Skip and Finish are together. |
| `edit-ui` | ● | — | — | ✓ | ✓ | ✓ native preview | P-Pages | — | The standalone inspector uses a narrow list with repeated Copy and Open source controls beside each long component ID. **After:** Expandable component names replace repeated command pairs. |
| `tool-editor` | ● | — | — | ✓ | ✓ | ✓ native preview | P-Pages | — | Settings, Back to Skills and Done are separated across three edges; the two-line source sits in a largely blank panel. **After:** Back and Done share a header; file and scope remain visible. |
| `failed-edit` | ● | ● | — | ✓ | ✓ | ✓ native preview | P-Pages | — | Mac: red read error above an empty editor without Reload. Web: red refusal directly below the second Save control, typed code retained. **After:** Mac skill read error has Retry and same-path last good source. Web document failure belongs to IDE. |
| `settings-appearance` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Appearance is repeated in the breadcrumb, heading and control group; the related pages form a third button strip above the choices. → Single breadcrumb and purpose, related pages and grouped theme and size controls. |
| `settings-keyboard` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Keyboard & Menus and Keyboard shortcuts take two headings before any actual shortcut. → One title before shortcut groups; commands and chords are aligned. |
| `settings-updates` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Version, signed status and update action sit together in a small row above a largely empty pane. → Installation facts, release state and available actions are separate. |
| `settings-edit_ui` | ● | ● | — | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | Technical component names line up beside repeated metadata tags; the muted provenance is hard to separate from commands. **After:** Filter and expand for provenance and actions; one host-only explanation. |
| `settings-inspector` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F3 | The selected width appears in the sentence and again in a small numeric segmented control. → One labelled width choice with units; reset sits below the options. |
| `settings-notifications` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Event headers and the switches below are widely separated. The shortest labels have very little hierarchy. → Event labels line up with Bell, OS and Sound; compact entries stack by event. |
| `settings-browser` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Sessions, folder paths and browser configuration sit under the broad Sessions & files heading, requiring scrolling to reach related actions. → Session lifetime, folder choices, configuration files and browser actions are grouped. |
| `settings-harnesses` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F6 | The large defaults matrix pushes account management below the fold; users must distinguish tabs from edit links and labels. → Account cards precede other defaults and Compare defaults is optional. |
| `settings-templates` | ● | ● | — | ✓ | ✓ | ✓ | P-Launch | F8 | Overrides, changes pending, sync and unlink share a dense card; apply and revision choices sit close together. **After:** Link and sync state precede preview. Actions grouped below it with Live and Pinned explained. |
| `settings-crew` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Model appears as both summary and field on Mac. Profile actions share one row with archive and clone. → The selected profile shows details; editing the model replaces its summary. |
| `settings-skills` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | The empty create form appears before the saved review skill, pushing its actions toward the bottom. → Installed skills precede optional creation and maintenance actions. |
| `settings-overlays` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | A pending overlay gives Save as new overlay, Approve and Reject comparable emphasis. Browser shows only local guidance. → Review the submitted version before approving or rejecting. Editing creates a separate copy. |
| `settings-instructions` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Several scope titles and separate Edit here actions must be read before the delivery preview. → File scope and delivery preview are distinct, with a single host explanation for remote edits. |
| `settings-tools` | ● | ● | — | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | Filter rows and the detail pane inside the Settings overlay duplicate the navigation density of the full Tools page. **After:** Search and Filters use the same toolbar as project tools. |
| `settings-atlas` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | The local prompt file is a separate card; model, memory and related settings are split among several quieter controls. → Purpose explains model and memory; prompt editing remains local. |
| `settings-learning` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Identity and memory controls use a small corner of a large overlay, with long muted explanations below short labels. → Identity, memory and retention controls grouped by purpose and authority. |
| `settings-jobs` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F4 | Every limit has its own Save button; the global pause control sits in the same hierarchy as numerical defaults. → Pause all schedules is separate from a disclosed limits editor. |
| `settings-machines` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Online and offline entries mix small state labels with several peer actions. Add machine uses another row of fields below. → Connection states and peer actions stay visible; adding a machine opens a separate form. |
| `settings-web` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Connection state, browser opt-in and paired-device actions share one card with a wide gap between label and control. → Connection status and paired browsers are distinct from local configuration actions. |
| `settings-safety` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Related destinations are a compact button strip above a much longer set of quiet explanatory rows. → Policy destinations are named links above the grouped safety controls. |
| `settings-confirmations` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | The dialog is mostly empty beneath two policy rows, leaving their muted explanatory text easy to miss. → Caller prompts and tab-close rules have distinct scope and empty feedback. |
| `settings-agent_access` | ● | ● | — | ✓ | ✓ | ✓ native, web, compact previews | P-Pages | — | The long suspended-grant warning competes with multiple tiny commands far to the right of each grant. **After:** Left-aligned actions and a scoped suspension explanation. |
| `settings-mods` | ● | ● | — | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | — | Pending approval and disabled/error are small labels next to similar repeated actions; error detail is less prominent than its controls. → Permission review and stopped/error states are labelled beside the relevant mod actions. |
| `session` | — | — | ● | ✓ | ✓ | ✓ phone previews | P-Inspector | F2 | The title truncates before “redirects” on portrait, even with the question count and toolbar collapsed. **After:** Two-line name keeps the question count and tools visible. |
| `peek` | — | — | ● | ✓ | ✓ | ✓ phone previews | P-Inspector | F2 | Portrait ends at a partial Background shells row; landscape has room for only the newest update above the composer. **After:** Summary rows keep the task count and working/waiting split visible. |
| `expanded` | — | — | ● | ✓ | ✓ | ✓ phone previews | P-Inspector | F2 | “2 running” includes the waiting reviewer. Landscape cuts off much of Crew below the first visible row. **After:** One working, one waiting; landscape places workers side by side. |
| `crew` | — | — | ● | ✓ | ✓ | ✓ phone previews | P-Inspector | F2 | Reviewer and Researcher both read Working although the reviewer is waiting for input. **After:** Reviewer waits for you while Researcher works. |
| `worker` | — | — | ● | ✓ | ✓ | ✓ phone previews and tests | P-Inspector | F1 F2 | The waiting Reviewer still reads Claude · Working above Pause Reviewer and Stop…. **After:** The waiting Reviewer has a message draft and confirmed Close tab, not a fake Pause. |
| `questions` | — | — | ● | ✓ | ✓ | ✓ phone previews | P-Inspector | F2 | The panel says At your Mac twice in portrait. In landscape the initial viewport shows Needs you, but not the question. **After:** One host hint; the first question is visible even in landscape. |
| `navigator` | — | — | ● | ✓ | ✓ | ✓ phone preview; shell pending | P-Desk | F5 | Attention counters stack above the horizontal session list. In landscape only part of the drawer fits above the composer. **After:** Portrait shows stacked rows with machine and project metadata, a short summary and named actions. Landscape still scrolls above the composer. |
| `session-tools` | — | — | ● | ✓ | ✓ | ✓ phone preview; shell pending | P-Desk | F3 | The New tab text runs into the first tab labels in both orientations. The navigation and filters appear above the tools. **After:** New tab has its own action row. Residual Bridge controls in this drawer depend on phone shell integration. |
| `disconnected` | — | ● | ● | | | | Foundation | — | The reconnect pill overlaps the session/project title rather than reserving its own space. |
| `shell-detail` | — | — | ● | ✓ | ✓ | ✓ phone previews and tests | P-Inspector | F1 | Running is followed by a blank shaded strip, with neither output nor an empty-state label. **After:** Explains unavailable output and offers Open shell. |
| `keyboard` | — | — | ● | ✓ | ✓ | ✓ phone previews | P-Inspector | — | After the landscape resize the terminal almost disappears; the floating browser control overlaps the input’s leading edge. **After:** Landscape places keys beside the composer and frees space for terminal lines. |

## Other dialogs, menus and transitions · inventory only

| File or surface | Native | Web | Phone | Inspected | Improved | Verified | Owner | Audit | BEFORE observation / evidence |
|---|:---:|:---:|:---:|:---:|:---:|:---:|---|---|---|
| Bridge overflow (bridge_menu) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** Named Bridge actions menu includes narrow-only utilities. |
| Session sort (sort_menu) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** Checked sort, grouping and density options share a kit menu. |
| Machine actions (machine_menu) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** Machine actions expose connection recovery and host restrictions independently of fold. |
| Add remote folder (folder) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** The dialog names the machine and accepts an explicit folder path. |
| Open remote web page (page) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** The port field reports invalid input inline before dispatch. |
| Rename machine (rename) | ○ | ○ | ○ | ✓ | ✓ | Reviewed; no dedicated capture | P-Desk | F5 | Not pictured separately. **After:** The target machine and Rename machine action are explicit. |
| Session peek (peek_dialog) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** Session title identifies the read-only terminal mirror. |
| Rename session (rename_session) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** A labeled name field separates Save and Cancel. |
| Session information (session_info) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** Session details precede Copy and Send; delivery remains explicit. |
| Rename project from session (rename_project) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** Labeled project field explains how to restore the folder name. |
| Deck overview and card menu | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** Grouped cards reuse the same session actions without duplicating session rows. |
| Hidden sessions and Show hidden | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** Named eye control toggles visibility; waiting survives hiding, not explicit filtering. |
| Pinned-only and Waiting-only filters | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** Filters exposes both options with checks and a compact combined count. |
| Needs you sort | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** Needs you first remains available independently of the attention grouping. |
| Machine needs login | ○ | ○ | ○ | ✓ | ✓ | Reviewed; no dedicated capture | P-Desk | F5 | Not pictured separately. **After:** The machine row keeps the login action and a reason; authority is unchanged. |
| Machine taken by another window | ○ | ○ | ○ | ✓ | ✓ | Reviewed; no dedicated capture | P-Desk | F5 | Not pictured separately. **After:** Taken machines offer Take back through the machine menu. |
| Machines tree (machine_tree) | — | — | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** The Machines dialog reuses the grouped list and dismisses on navigation. |
| Session sort on phone | — | — | ○ | ✓ | Shared with P-Inspector | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** Phone sort remains in session actions; the vertical list follows the same order. |
| Session row actions on phone | — | — | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F5 | Not pictured separately. **After:** The trailing action targets the named session, not necessarily the current one. |
| Applied settings (applied-dialog) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F3 | Not pictured separately. **After:** Key-value facts and their provenance are scrollable; unavailable flag editing names the host. |
| Continue elsewhere (handoff_menu) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F3 | Not pictured separately. **After:** The continuation menu names each destination and preserves disabled entries. |
| Browser comments confirmation (comments_ask) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F3 | Not pictured separately. **After:** Drop and close is distinguished from sending or cancelling. |
| New app tab (app_form) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F3 | Not pictured separately. **After:** New app tab uses a named dialog and separates declared apps from command entry. |
| New tab list (new_menu) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F3 | Not pictured separately. **After:** The desktop plus and the phone New tab toolbar open the same named menu. |
| Checkout actions (checkout_menu) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F3 | Not pictured separately. **After:** Long checkout labels use middle elision. Worktree actions stay capability-aware. |
| Pane operations (pane_menu) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F3 | Not pictured separately. **After:** A named pane menu lists split and zoom commands with shortcuts. |
| Split and zoomed work areas | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F3 | Not pictured separately. **After:** The status row preserves pane count and zoom state independently of Inspector visibility. |
| Pinned tab | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F3 | Not pictured separately. **After:** Pinned tabs stay nonclosable; the strip distinguishes focused tabs from project modes. |
| Exited agent restart | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F3 | Not pictured separately. **After:** Restart stays beside the focused tab; chat and project launch controls stay distinct. |
| Agent reload required | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | F3 | Not pictured separately. **After:** Reload actions share the tab toolbar; changed paths use middle elision. |
| Notifications action menu | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | — | Not pictured separately. **After:** Mark all read is disabled at zero unread; Clear notifications is a separate destructive item. |
| Update downloading | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | — | Not pictured separately. **After:** A live downloading message replaces all offer actions. |
| Update ready to install | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Desk | — | Not pictured separately. **After:** Restart to update carries the effects or refusal reason and respects install availability. |
| Update failure | ○ | ○ | ○ | ✓ | ✓ | Reviewed; no dedicated capture | P-Desk | — | Not pictured separately. **After:** The error detail accompanies Retry update. |
| Inline quick answer | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Inspector | F2 | Not pictured separately. **After:** Quick choices respect the local window capability. |
| Queued answer revision | ○ | ○ | ○ | ✓ | ✓ | ✓ native action-items scene | P-Inspector | F2 | Not pictured separately. **After:** Edit answer reopens the prior draft; the selected revision reaches the fake agent. |
| Worker message draft | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua and phone tests | P-Inspector | F2 | Not pictured separately. **After:** Steer and Message use separate drafts and commands. |
| Question with free text | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua and phone tests | P-Inspector | F2 | Not pictured separately. **After:** Separate drafts by tab and question; failed sends keep the draft. |
| Question with multiple choices | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Inspector | F2 | Not pictured separately. **After:** Full-width choices; picks are not sent until Submit. |
| Completed tasks | ○ | ○ | ○ | ✓ | ✓ | ✓ native and web previews | P-Inspector | F2 | Not pictured separately. **After:** Shows task progress and the count tucked under Show completed. |
| Folded usage | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Inspector | F2 | Not pictured separately. **After:** The device owns the fold and the summary names its host. |
| Mod-contributed panel | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua trees | P-Inspector | F2 | Not pictured separately. **After:** Preserved the mod slot inside the scrollable sections. |
| Worker close confirmation | — | — | ○ | ✓ | ✓ | ✓ phone tests | P-Inspector | F1 | Not pictured separately. **After:** Names the tab and process consequence; pinned tabs are protected. |
| Worker draft while main prompt has focus | — | — | ○ | ✓ | ✓ | ✓ phone tests | P-Inspector | F1 | Not pictured separately. **After:** Worker replies stay separate from the main prompt and restore focus. |
| Shell detail with real output | — | — | ○ | ✓ | ✓ | ✓ phone tests | P-Inspector | F1 | Not pictured separately. **After:** Shows actual output, distinct from loading, empty or unavailable. |
| Question groups and answer detail | — | — | ○ | ✓ | ✓ | ✓ phone tests | P-Inspector | F1 | Not pictured separately. **After:** Unknown activity no longer implies work is continuing. |
| Panel detail | — | — | ○ | ✓ | ✓ | ✓ compact web tests | P-Inspector | F1 | Not pictured separately. **After:** Session details preserve protected notices and panel action permissions. |
| Take Back followed by stale action | — | — | ○ | ✓ | ✓ | ✓ phone tests | P-Inspector | F1 | Not pictured separately. **After:** A change of control invalidates the old decision without losing drafts. |
| Project sort (project_sort) | ○ | ○ | ○ | ✓ | ✓ | ✓ UI tests | P-Launch | F8 | Not pictured separately. **After:** Named kit menu, sort button moves beside search on compact. |
| Project actions (project_menu) | ○ | ○ | ○ | ✓ | ✓ | ✓ UI tests | P-Launch | F8 | Not pictured separately. **After:** Named menu reachable from the row as well as right-click. |
| Saved session actions (session_menu) | ○ | ○ | ○ | ✓ | ✓ | ✓ UI tests | P-Launch | F8 | Not pictured separately. **After:** Named sibling menu alongside resumable project sessions. |
| Start tab (start) | ○ | ○ | ○ | ✓ | Compact host retest pending | ✓ | P-Launch | F8 | Not pictured separately. **After:** Tab-specific launch name, account and flags before the action. |
| Remote launch (remote_start) | ○ | ○ | ○ | ✓ | ✓ | ✓ | P-Launch | F8 | Not pictured separately. **After:** Machine, path and installed harness choices precede launch; revision guard retained. |
| Unsupported remote launch (unavailable) | ○ | ○ | ○ | ✓ | ✓ | ✓ UI test | P-Launch | F8 | Not pictured separately. **After:** Retains stale-target refusal and offers Cancel; no fallback launch. |
| Add project (add_project) | ○ | ○ | ○ | ✓ | Compact host retest pending | ✓ | P-Launch | F8 | Not pictured separately. **After:** Folder field, inline path error, paste and Add project; chooser and recents retain host checks. |
| Open folder (open_folder) | ○ | ○ | ○ | ✓ | Compact host retest pending | ✓ | P-Launch | F8 | Not pictured separately. **After:** Named disabled host action with an explanation; recent folders show path and purpose. |
| Rename project (rename) | ○ | ○ | ○ | ✓ | ✓ | ✓ Web, phone | P-Launch | F8 | Not pictured separately. **After:** Permanent label, Cancel and explicit Save in the rename dialog. |
| New chat | ○ | ○ | ○ | ✓ | ✓ | ✓ | P-Launch | F8 | Not pictured separately. **After:** Chats location and instructions before harness, account and named start action. |
| Chat details (chat_dialog) | ○ | ○ | ○ | ✓ | ✓ | ✓ | P-Launch | F8 | Not pictured separately. **After:** Independent chat sheet with scrollable choices and Cancel before Start. |
| Chat actions (chat_menu) | ○ | ○ | ○ | ✓ | ✓ | ✓ UI tests | P-Launch | F8 | Not pictured separately. **After:** Named row menu; rename supports explicit Save and cancellation. |
| Chat sort (chat_sort) | ○ | ○ | ○ | ✓ | ✓ | ✓ UI tests | P-Launch | F8 | Not pictured separately. **After:** Labeled sort button and kit menu retain visibility and sort actions. |
| Missing project | ○ | ○ | ○ | ✓ | ✓ | ✓ Web, phone | P-Launch | F8 | Not pictured separately. **After:** Missing badge, inert launch target, separate Forget missing action. |
| Template apply preview | ○ | ○ | ○ | ✓ | ✓ | ✓ | P-Launch | F8 | Not pictured separately. **After:** Selection, mode, resolution and reason grouped in the preview. |
| Template pin and sync | ○ | ○ | ○ | ✓ | ✓ | ✓ UI tests | P-Launch | F8 | Not pictured separately. **After:** Apply choices explain revision behavior; sync names affected Live projects. |
| Dry Dock manifest (manifest_dialog) | ○ | ○ | ○ | ✓ | Compact host retest pending | ✓ UI tests | P-Launch | F8 | Not pictured separately. **After:** Kit dialog with scrollable resource details. |
| Dry Dock inline creation (dialog) | ○ | ○ | ○ | ✓ | Compact host retest pending | ✓ UI tests | P-Launch | F8 | Not pictured separately. **After:** Same setup and review, with live-write confirmation retained. |
| Dry Dock reopen | ○ | ○ | ○ | ✓ | Compact host retest pending | ✓ existing mounts | P-Launch | F8 | Not pictured separately. **After:** Named touch target and meaningful count; retains open, resume and new launch routing. |
| Model choices (models) | ○ | ○ | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F6 | Not pictured separately. → Current value opens a menu; Escape closes it before leaving Settings. |
| Setup paths (paths) | ○ | ○ | ○ | ✓ N | ✓ N | ✓ N | P-Settings | F6 | Not pictured separately. → Suggested folders open on demand; a new picker result wins over an older draft. |
| Settings search matches | ○ | ○ | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F6 | Not pictured separately. → Result counts, live controls and jumps to the owning section share the same setting labels. |
| Settings no matches | ○ | ○ | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F6 | Not pictured separately. → A no-matches state offers examples and Clear search. |
| Account rename error | ○ | ○ | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F6 | Not pictured separately. → Inline error keeps typed name and focus. Escape cancels the edit first. |
| Remove account confirmation | ○ | ○ | ○ | ✓ N/W/P | ✓ N/W/P | ✓ N/W/P | P-Settings | F6 | Not pictured separately. → Names the account and explains the folder stays. Cancel precedes Remove. |
| Configuration file list | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → Kept scoped browse and search with stale-result protection and explicit empty feedback. |
| Shared instructions editor (settings-editor) | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → File scope and delivery stay visible; document editing remains at the named Mac. |
| Skill adoption preview | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → Installed skills first; preview remains a separate decision before applying. |
| Skill conflict | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → Conflicts stay in adoption review rather than opening a blank skill editor. |
| Skill trust confirmation | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → Trust is an explicit, separate confirmation, not part of creating a skill. |
| Skill archive and restore | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → Removed skills and Restore stay separate from active skill controls. |
| Crew clone | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → Clone reveals the target scope and new slug beside the selected profile. |
| Crew archive confirmation | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → Archival needs explicit confirmation distinct from permanent deletion. |
| Crew reset | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → Reset to default names the action and offers Cancel before the hash-checked reset. |
| New overlay proposal | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → One editor, required version or command, Cancel then Save; existing decisions remain separate. |
| Machine add error | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → A failed add keeps the entered target and shows the reason in the form. |
| Update check in progress | ○ | ○ | ○ | ✓ N · W/P host | ✓ N · W/P host | ✓ N · W/P host | P-Settings | F6 | Not pictured separately. → Checking state disables another check; status and actions stay separate. |
| Setup checklist preview (setup_preview) | — | ○ | ○ | ✓ W/P | ✓ W/P | ✓ W/P | P-Settings | F6 | Not pictured separately. → Desktop preview is read-only and closes locally. Compact shows the host and agent status. |
| Browser settings and text size (DeviceSheet) | — | ○ | ○ | ✓ W/P | ✓ W/P | ✓ W/P | P-Settings | F6 | Not pictured separately. → This browser explains local scope, displays the current size and wraps touch controls. |
| Push activation | — | ○ | ○ | ✓ W/P | ✓ W/P | ✓ W/P | P-Settings | F6 | Not pictured separately. → Loading and failure are explicit, with Retry and a separate test action. Offline fixtures only. |
| Unpair confirmation | — | ○ | ○ | ✓ W/P | ✓ W/P | ✓ W/P | P-Settings | F6 | Not pictured separately. → Consequences and Cancel precede Unpair; Escape cancels confirmation first. |
| Job model picker (list) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua tests | P-Pages | F4 | Not pictured separately. **After:** Named model picker, same custom IDs and thinking presets. |
| Edit job | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua tests | P-Pages | F4 | Not pictured separately. **After:** Existing schedules and drafts retained; status comes from the current row. |
| Run history | ○ | ○ | ○ | ✓ | ✓ | ✓ native scene steps | P-Pages | F4 | Not pictured separately. **After:** History distinguishes completed runs from live output. |
| Discard job edits | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua tests | P-Pages | F4 | Not pictured separately. **After:** Keep editing before destructive Discard; draft guards retained. |
| Run report | ○ | ○ | ○ | ✓ | ✓ | ✓ native scene steps | P-Pages | F4 | Not pictured separately. **After:** Open last report remains in expanded history. |
| Reassign owner | ○ | ○ | ○ | ✓ | ✓ | ✓ native scene steps | P-Pages | F4 | Not pictured separately. **After:** Named controls, same owner-only command and stable original group. |
| Schedule paused during run | ○ | ○ | ○ | ✓ | ✓ | ✓ native scene steps | P-Pages | F4 | Not pictured separately. **After:** Running and Paused shown together; Pause job does not interrupt the current step. |
| Global pause | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua tests | P-Pages | F4 | Not pictured separately. **After:** Host beside Pause all jobs / Resume all jobs; arguments remain global. |
| Stopped run | ○ | ○ | ○ | ✓ | ✓ | ✓ native scene steps | P-Pages | F4 | Not pictured separately. **After:** The scheduler’s user-stop result is shown as Stopped without editing recurrence. |
| Tool options (options) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua tests | P-Pages | — | Not pictured separately. **After:** Named trace menu and selected choice. |
| Tool scope menu (scopes) | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua tests | P-Pages | — | Not pictured separately. **After:** Status and harness choices behind Filters. |
| Global tool confirmation (global-confirm) | ○ | ○ | ○ | ✓ | ✓ | — | P-Pages | — | Not pictured separately. **After:** Single question, impact text, then Cancel and specific change. |
| Compare workspaces | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua tests | P-Pages | — | Not pictured separately. **After:** Comparison remains horizontal with distinct override state. |
| Tool trace | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua tests | P-Pages | — | Not pictured separately. **After:** Selected tool details expose Trace and its resolution steps. |
| Tool creation | ○ | ○ | ○ | ✓ | ✓ | ✓ web and native entry points | P-Pages | — | Not pictured separately. **After:** New… opens skill or Crew creation within the detail pane. |
| Dry Dock resources | ○ | ○ | ○ | ✓ | ✓ | ✓ desktop and compact Lua tests | P-Pages | — | Not pictured separately. **After:** Neutral resource cards distinguish isolated and live mounts. |
| Dry Dock add folder | ○ | ○ | ○ | ✓ | ✓ | ✓ desktop and compact Lua tests | P-Pages | — | Not pictured separately. **After:** Persistent alias, folder and branch labels with duplicate protection. |
| Live-write warning | ○ | ○ | ○ | ✓ | ✓ | ✓ desktop and compact Lua tests | P-Pages | — | Not pictured separately. **After:** Shared Git data and direct symlink writes have distinct explanations. |
| Empty Atlas inbox | ○ | ○ | ○ | ✓ | ✓ | — | P-Pages | — | Not pictured separately. **After:** Empty feedback only if the load did not fail. |
| Failed Atlas read | ○ | ○ | ○ | ✓ | ✓ | — | P-Pages | — | Not pictured separately. **After:** Load error replaces the empty state, preserving supplied rows. |
| Memory preview and edit | ○ | ○ | ○ | ✓ | ✓ | ✓ desktop and compact Lua tests | P-Pages | — | Not pictured separately. **After:** View, Lock and Save use explicit intent; masked-note guards preserved. |
| Dismissed log entries | ○ | ○ | ○ | ✓ | ✓ | ✓ desktop and compact Lua tests | P-Pages | — | Not pictured separately. **After:** Dismissed entries have a distinct empty message. |
| New grant | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua tests | P-Pages | — | Not pictured separately. **After:** Cancel precedes Grant until revoked. |
| Revoke grant | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua tests | P-Pages | — | Not pictured separately. **After:** Revoke access is a danger action on its own grant. |
| Undo group | ○ | ○ | ○ | ✓ | ✓ | ✓ Lua tests | P-Pages | — | Not pictured separately. **After:** Undo group stays adjacent to the affected history group. |
| Tool editor unsaved changes (confirm) | ○ | — | — | ✓ | ✓ | ✓ Lua tests | P-Pages | — | Not pictured separately. **After:** Danger Discard, Keep editing and Save retain existing checks. |
| Tool sharing | ○ | — | — | ✓ | ✓ | ✓ Lua tests | P-Pages | — | Not pictured separately. **After:** Harness and project choices use kit selection and retain scope safeguards. |
| Tool source preview | ○ | — | — | ✓ | ✓ | — | P-Pages | — | Not pictured separately. **After:** Single Preview/Source toggle next to Save. |
| File context menu (file_menu) | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Multi-selection menu (multi_menu) | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Rename and collision | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Move or copy failure | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Confirm Trash | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Diff staged | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Diff committed | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Discard hunk | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Editor find and replace | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Markdown source and preview | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Inspect comment draft | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Inspect review queue | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Dirty preview kept open | ○ | ○ | ○ | | | | P-IDE | — | Not pictured separately. |
| Editor native context menu | ○ | — | — | | | | P-IDE | — | Not pictured separately. |
| Terminal link context menu | ○ | — | — | | | | P-IDE | — | Not pictured separately. |
| macOS application menu bar | ○ | — | — | | | | P-IDE | — | Not pictured separately. |
| Protected confirmation (approval) | ○ | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Hover | ○ | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Pressed | ○ | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Keyboard focus | ○ | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Disabled | ○ | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Reduced motion | ○ | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Pair host | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Away and takeover | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Initial connection | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Loading interface | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Unsupported core recovery | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Outdated page recovery | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Host unavailable recovery | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Refused tree recovery | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Interface reset | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Diagnostics | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Protected confirmation bar | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Toast with undo | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Open link sheet | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Copy sheet | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Select terminal text sheet | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Read-only terminal mirror | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Document conflict and comparison | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
| Platform-only surface card | — | ○ | ○ | | | | Foundation | — | Not pictured separately. |
