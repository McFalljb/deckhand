# Polish v2: a first-class control plane

Audit of `main` at `973f7865` (0.26.1), 2026-12-16. It replaces the visual parts of
[POLISH-PLAN.md](POLISH-PLAN.md) Wave 4 and the current [DESIGN-STANDARD.md](DESIGN-STANDARD.md).
Keep that plan's behavior rules (state vocabulary, Stop run vs Pause job, launch order, no
dead ends): they are right. What they produced looks like a debug panel, because nothing in that
process judged how a screen looks.

## Scope: the UI changes, the product does not

No feature, command, protocol field, selector view or job/harness behavior is added, removed or
renamed. Every action a screen offers today stays reachable (it may move into a ⋯ menu, a select or
a details pane). Guards:

- **Command parity check** (`scripts/check-ui-parity.py`, Phase 1): for each bundled component,
  the core commands it references (string literals matched against `schema/released-v1.json`
  command types) plus its native actions must be a superset of the same set at `973f7865`.
  Baseline: 462 references to 386 commands. A drop fails unless listed with the user's approval.
- **Scenes stay the behavior oracle.** They address nodes by key (`job:<id>/actions`,
  `setting:<id>`, ...). Keep keys; where a redesign must move one, update the scene in the same
  commit and say so.
- **Per-screen feature inventory** in each lane's brief (Jobs below), ticked against the after
  shots.

Jobs inventory (all kept): scopes All / Projects / Dry Docks / Standalone / Atlas / Chats / this
project; search by job, owner, host, folder; machine groups (fold) and owner groups; counts
(total, running, need you, on other machines); Pause / Resume all jobs with host; spending limit
reached; New job; per job: status (Running, Invalid note, Needs you, Queued, Stopped, Passed,
other last status, Disabled, Ready), Paused, unread, owner, schedule, folder, progress, last
headline, error, paused reason, prompt, model and timeout; Run now / Stop run; Pause job / Resume
job; Enabled; Edit job… (Mac) / View job… (web); Edit note / Open note; Reassign owner (workspace,
Atlas, Chats, none); Delete job (not while running); run history; running log tail (run id,
duration, turns); Open last report; remote jobs read-only with their needs-you reasons; details
pane Overview / Runs / Note; compact profile; web read-only rules.

## What Deckhand is (the intent every screen serves)

1. **The harness control plane.** One place to install, sign in to, configure and inspect every
   harness (pi, Claude Code, Codex, Antigravity, Copilot): accounts, models, flags, instructions,
   skills, crew, MCP, extensions, per scope (global, project, machine). Settings, Tool library,
   Instructions and the project Settings tab are this pillar. **It is the product's center, and
   today it is its weakest surface.**
2. **The desk where harnesses run.** Sessions, tabs, terminal, editor, browser, Inspector, and the
   IDE on any folder.
3. **The job system.** Scheduled and on-demand runs, their owners, history and limits.
4. **A UI users can make their own.** Every screen is Lua; users override components, mods add
   them, all hot-reloaded. So **polish has to live in the kit, theme tokens and renderer**, not in
   per-screen literals or web CSS keyed to element names. A user who rewrites a component built
   from the kit keeps the polish; a user who builds a new one gets it for free.

## References

Captured locally (not in git): `~/Documents/Deckhand-UX-Review/references/`:
`t3-settings-s.png`, `t3-providers-s.png`, `t3-scheduled-s.png`, `t3-main-s.png` (T3 Code) and
`codex-settings-s.png` (Codex). Current Deckhand: `build/polish-preview/native/` (240 shots).

What they do, measured from T3 Code's bundled CSS and the shots:

| Aspect | T3 Code / Codex | Deckhand today |
|---|---|---|
| Canvas | Neutral: `#000` / `#111` card (Codex `#1a1a1a`) | Navy tint on every surface |
| Edges | White at 8% alpha; input edge 11%; hover 4%; selected 6–8% | `line_strong` `#98a8be` on every field (3:1 rule) |
| Accent | Primary action, switch on, focus ring, link. Nothing else | Accent text, accent edges, accent badges, blue selected slabs |
| Gray text | `#a3a3a3`, same size as body | Gray forces the 11 pt font (`tone` → `FONT_UI_SMALL`) |
| Weights | Regular for nearly all text; 500 for titles | `medium` renders semibold; 141 bold assignments |
| Settings | Modal inset ~40 px from the window; header = breadcrumb + ×; no footer | 960 px modal, weak scrim, ×, Done and "Return to…" footer |
| Settings row | Title + one-line gray description left, control right, hairline between rows | Control under label, beside it or full width, depending on kind |
| Choices | Dropdown pill (28–32 px) or switch | Loose quiet buttons ("System Light Dark") |
| Scope | One sentence: "Applying settings for [All projects ⌄] on [machine ⌄]" | `Global + Harbor` badge in the header |
| Lists | Master/detail in one card (Providers); schedules in words ("Daily at 02:00") | Nested group bars, chevrons, cron-ish text |
| Empty state | What it is, how a run works, start-from-example cards | One line |

## Root causes (fix once, every screen improves)

1. **Type scale is coupled to color.** Three sizes (13 / 11 / 18), `medium` = semibold, gray =
   small (`src/ui_tree.odin` `uit_weight`, `web/src/uitree/uitree.css:120`).
2. **Missing kit controls:** select (dropdown), segmented control, setting row, grouped list,
   table, row hover actions, page header with scope sentence. `ui.table` exists but is unused.
3. **Harsh edges, weak elevation:** bright field outlines, near-invisible modal scrim, no shadow.
4. **Selection said four ways:** fill + accent edge + accent text (+ accent card border).
5. **Help text on every control** (the honesty rules became paragraphs).
6. **Styling split three ways:** 122 web CSS rules target Lua keys (`[data-uit-key=...]`), native
   has none; raw literals (`min_h` 12 values, `pad` ~15 combinations) in components.

## The standard (replaces DESIGN-STANDARD.md in Phase 0)

Desktop, logical points. Touch keeps its 44 pt targets.

- **Type** (separate `size` from `tone`; any size in any tone):
  `caption` 12/16 · `body` 13/18 (default) · `label` 13/18 weight 500 · `title` 15/20 weight 500
  (section titles, once per group) · `heading` 18/24 weight 600 (once per surface) ·
  `display` 24/30 weight 400 (empty-state hero only). Weights: 400, 500, 600 only.
- **Space:** 4, 8, 12, 16, 24, 32. Row inset 12–16; between groups 24–32.
- **Controls:** height 28 dense / 32 default; radius 6 control, 10 group/card, 12 modal.
- **Surfaces:** `bg_app` < `bg_sidebar` < `bg_panel` (group card) < `bg_overlay` (menu, modal).
  Edges are alpha over the surface: `border` 8%, `border_input` 11%, `hover` 4%, `pressed` 8%,
  `sel` the accent at 8–13%, capped by the contrast test (selected text, secondary and muted text
  and the accent stay ≥4.5:1 on `sel` over every surface, hovered and pressed). Modal: scrim ~60% black + shadow. No 3:1 rule for outlines: a field is
  identified by fill + edge; the focus ring carries contrast (≥3:1). Text stays ≥4.5:1.
- **Colour** (user, 2026-12-17: more colour everywhere, superseding "accent only on actions"):
  accent selection; per-area identity tints (Atlas violet, Dry Dock teal and the like tint their
  own area's header, banner and selection, not only a mark); harness brand colours on harness
  icons and rows; stronger status colour (a status glyph + word, and a tinted wash where a row or
  banner is about that status). Tints use the `"<token>/<NN>"` syntax (UI-API.md), so they follow
  the look. Selected text keeps ≥4.5:1 (theme contrast tests); other tints are the author's call.
- **Selection:** the `sel` fill (an accent tint). A 2 px leading edge on a selected vertical tab,
  tree item or growing button with children and no border of its own (UI-API.md "Themes" has the
  exact rule; plain `ui.row` selections get the fill only); in Dry Docks and Atlas the edge is
  `dock_accent` / `atlas_accent` on their `dock_sel` / `atlas_sel` fill. A selected segment gets an
  `accent/45` edge. Active tab: 2 px underline. Focus: ring.
- **Copy:** a label plus at most one line of description. Anything longer goes in a tooltip
  (an `info` glyph) or the guide. Schedules, times and sizes in words ("Daily at 09:00",
  "2 min ago").
- **Themes** (user, 2026-12-16): **Standard** dark and light, neutral like T3 Code and Codex,
  built from these numbers; **Ghostty** dark and light, kept and re-derived from the same roles;
  and a new **Deckhand** signature theme with its own colors, designed with the user in Phase 2e.
  Study 06, Graphite and Warm stay available (themes are a feature) and get the same role
  treatment. The default is chosen with the user once Standard and Deckhand exist.

## Colour (user, 2026-12-17: "more colour everywhere")

Existing theme tokens only, foreground only: glyphs, status words and small marks, never whole
rows or blocks. Every token below passes 4.5:1 as text on every surface in all four themes, dark
and light, also under the hover, pressed and selected fills (lowest: 5.4:1, Ghostty dark `error`
on a selected row in a menu). `pop` is a surface (`bg_elevated`), not a hue; `hi` is `accent`.

| Status | Token | Where |
|---|---|---|
| Working | `running` | glyph + word: session rows, Inspector, Crew, job and run status, Fleet |
| Waiting for you / Needs you | `waiting` | the same, plus "N need you", the Inspector's Needs you button |
| Question / approval | `question` | |
| Error | `error` | |
| Offline | `offline` | |
| Done / Finished / Passed | `done` | |
| Unread | `accent` | session rows' bell and word |
| Idle, Ready, Stopped, Blocked | `text_secondary` | |

| Harness | Token | Why |
|---|---|---|
| pi | `running` | the blue-cyan of pi's logo |
| Claude Code | `warm` | Clawd's orange |
| Codex | `green` | OpenAI's green |
| Antigravity | `question` | Google blue, the same in every theme (`accent` is orange in Warm) |
| Copilot | `purple` | Copilot's violet |

pi's and Claude's logos draw in their own colours (the renderer ignores fg for a logo); Codex,
Antigravity and Copilot glyphs take the token on session rows, New session's session rows, the
Inspector header and Context, and Fleet. In the New session and New chat harness choice the
chosen harness's segment (name and glyph) takes its token; the others stay quiet.

| Area | Token | Glyph |
|---|---|---|
| Dry Docks | `dock_accent` | anchor (always, not only while open) |
| Atlas | `atlas_accent` | unchanged |
| Projects | `accent` | folder |
| Chats | `purple` | chat (also open chats' rows; shares Atlas's violet hue) |
| Open in IDE | `green` | folder_open |
| Jobs | `warm` | clock (nav, All jobs and Jobs headings, job notifications) |
| Mods | `question` | file_package (nav, the Mods page's heading and its cards' default glyph; the nav dot uses `waiting`) |
| Usage | `running` | info (nav, the Usage header; its meters already use `running`) |
| Settings | `offline` | sliders (a quiet slate: Settings is a tool, not a place) |

The glyph takes the area colour; the label keeps the text colour. Tinted backgrounds per area
(Dry Docks' `dock_bg`/`dock_sel` pattern for every area) wait for the tint syntax (`"token/NN"`).

## Kit v2 (`ui/deckhand/kit.lua`, public to users and mods)

| Helper | Shape |
|---|---|
| `kit.page{label, scope, actions}` | Breadcrumb title, optional scope sentence, trailing actions |
| `kit.scope{parts}` | "Applying settings for [Global ⌄] on [This Mac ⌄]": text + selects |
| `kit.group{label, action}` | Section title outside; rows inside a `bg_panel` card, hairlines between |
| `kit.setting{label, desc, control}` | Title + one-line description left, control right; stacks below ~520 px |
| `kit.select{label, value, options}` | Dropdown pill opening `kit.menu`; keyboard and search for >8 options |
| `kit.segmented{options, value}` | Track with a raised selected segment; 2–4 options |
| `kit.table{columns, rows}` | Fixed/grow columns, tabular numerals, right-aligned meta, hover row actions |
| `kit.master_detail{list, detail}` | One card: list left, detail right (Providers pattern) |
| `kit.empty{title, body, examples, explain}` | Hero empty state with example cards |
| existing `button`, `field`, `menu`, `status`, `dialog` | Restyled to the standard; `field` gets `border_input`, focus ring |

Every helper returns ordinary nodes. Move the 122 key-targeted web CSS rules into kit props, so
native and web draw the same thing and overrides inherit it. Add **Edit UI › Kit gallery**: every
helper in every state (rest, hover, pressed, focus, selected, disabled, error, loading), which
users browse to build components and the capture harness shoots in all themes.

## Phases

| Phase | Work | Done when |
|---|---|---|
| **0 Renderer** (one lane, native + web) | `size` prop and medium weight (SF Pro Medium font set); alpha edges + `border_input`; scrim and shadow; neutral selection; new default theme; rewrite DESIGN-STANDARD.md to the standard above | Kit gallery renders identically on native and web; existing scenes green |
| **1 Kit v2** | Helpers above; gallery; web key-CSS rules moved into kit; literal-count script (trend, not cap) | Gallery shots in all themes; UI-API.md documents each helper |
| **2a Settings** (modal, kept) | Inset modal (window − 40 px, max ~1240×880); header = breadcrumb + scope sentence + ×; no footer. Nav: search with `/`, flat items, plain-case group labels, subpages become nav items. Content column ≤ 760 px. Harnesses = master/detail (harness list with version, status, toggle; detail: Status, Accounts, Defaults (model, thinking, flags), Instructions, Tools). Accounts = table with Default badge and row ⋯ menu | Side by side with `t3-settings` / `t3-providers` |
| **2b Jobs** | Header: title, scope sentence (owner, machine), search, New job, ⋯ (Pause all). `kit.table`: status · name + owner · schedule in words · next run · last run · hover Run/⋯. Machine groups only when >1 machine has jobs. Detail: name, status, actions, then tabs Overview / Runs / Note at the top. Empty: `kit.empty` with "How a run works" and example jobs | Side by side with `t3-scheduled` |
| **2c Forms** | Job sheet, New session, Add account, Dry Dock create: `kit.setting` rows, selects/segmented instead of chips, step cards with ⋯ and "Add step ⌄", fixed footer (quiet left action · Cancel · primary). New session: Account and Model become selects; Project setup moves out of the launch column | No chip rows; footer always visible at 1024×700 |
| **2d Desk** | One header row: breadcrumb + project modes (segmented) + Inspector toggle; tab strip only for >1 tab; drop the "This Mac" status bar (machine goes in the breadcrumb when remote). Sidebar: New / Atlas, search, one "2 need you · Next" line only when >0, sessions grouped by project with regular-weight titles and harness icons, filters in a menu, destinations as a compact bottom group. Inspector: no bordered boxes; muted section labels | First session row within 140 px of the top |
| **2e Signature theme** | Two or three palette directions for the Deckhand theme shown as Kit gallery + busy desk shots; user picks; tune for contrast in dark and light | User picks one |
| **3 Copy** | Cut help text ~50%; rest into `info` tooltips; schedules and times in words | Diff of strings reviewed |
| **4 Sign-off** | Full capture matrix; every lane's shots side by side with the references; review by eye, then the usual reviewers | User approves the side-by-side |

2a–2d run in parallel lanes after Phase 1 (each owns its files). Each lane records before/after
shots with `tests/scripts/polish-capture.sh after --preview --screen ...`.

## Decisions (user, 2026-12-16)

- The 3:1 outline rule is dropped; the old design standard is not binding.
- Settings stays a modal (larger, inset, T3-style).
- Explanatory text moves to tooltips.
- References are T3 Code and Codex, captured locally.
- UI only: the feature set, commands and APIs (jobs included) do not change.
- Themes: Standard and Ghostty dark/light, plus a Deckhand signature theme. Default chosen later.

## Approved API changes (user, 2026-12-16)

- `ui.text` `size` (caption, body, title, heading, display), independent of `tone`; `medium` renders 500.
- Kit v2 helpers (page, scope, group, setting, segmented, select, table, empty, master_detail).
- `theme_check` drops the 3:1 floor for `line_strong`; `focus` keeps 3:1, text 4.5:1.
- Tints (2026-12-17): any colour prop (`bg`, `fg`, `border`, and kit props passing one on) takes
  `"<token>/<NN>"`, the token at NN% (1–99) of its alpha. Wire: `s.bg_alpha`, `s.fg_alpha`,
  `s.border_alpha` (old clients ignore them and draw the plain token).
- Reveal (2026-12-17): `reveal = "hover"` on a small row action: laid out, but drawn and hit only while its
  parent is hovered, focused within, selected (or has a selected child) or holds the open menu's
  trigger; Tab and screen readers reach it as ever; touch always shows it. Wire: `s.reveal` (old
  clients draw it always). The sidebar's row ⋯, ⓘ, project heading ⋯ and machine ⋯ use it on
  desktop. Refused on, and inside, a dialog, menu, tooltip, scroll, virtual list, stack, split,
  surface, native, slot or `clip = true` node (a tooltip inside is fine): a floating layer, a
  scroll's scissor or a surface would escape the window's veil and not the browser's opacity, so
  the contract is cut to what both draw the same.

Pending the user: new bundled theme names (Standard, Deckhand) extend `set_theme`'s values in
`schema/released-v1.json`. Until approved, Graphite carries the Standard look.

Follow-up (user question): a machine-readable JSON Schema of the UI API (nodes, props, kit, tokens,
selectors) generated from the same sources as `ui/api.lua`, for editor validation and mod tooling.

## Testing rule (user, 2026-12-16)

No tests that pin how a piece looks (sizes, colours, which row holds which control). Tests guard
behaviour and contracts: actions still fire, Esc and dismissal work, wire round-trips, the parity
guard, theme mirrors, contrast floors. A redesign that breaks a presentation-only assertion deletes it;
one that breaks a behaviour assertion updates the scene path and keeps the assertion.

## Lessons from the first lanes (stale base, stopped)

- Scenes match each keyed ancestor exactly (unkeyed nodes get `row#3`-style keys): adding a wrapper
  changes paths. Decide the structure, then update `tests/scripts/*.txt` in the same commit. Keep
  hit targets as direct children of the node a scene asserts absence under (`options/missing`).
- Settings: × and Esc are the `back` intent (search, then subpage, then close); a dirty draft blocks
  dismissal. Keep a `done` path. `sub:<id>` links are found under `content`. Every setting belongs to
  exactly one section.
- Renderer: the selection edge is one rule, `uit_sel_edge` (`src/ui_tree.odin`) and `selEdge`
  (`web/src/uitree/tokens.ts`), held together by `tests/ui-wire/sel-edge.txt`; Lua cannot see the window size.
- Jobs: the sandbox has no clock; "Next run" needs a core-provided string. Plain-word schedules can
  be derived from `manual` / `every N[mhd]` / `at …` / 5-field cron; unknown stays raw.
- `kit.segmented` gives the selected option no action; tests that press the current value must not.
- Bundled Lua edits change the UI hash in `tests/ui-wire/w06/desk_*.jsonl`; `./build.sh test`
  rewrites them; commit the refreshed files.


- `tools/polish-capture/live.py SCREEN`: a live, isolated preview of one fixture screen that
  hot-reloads this checkout's `ui/`.
- `tools/theme-sync.py`: copy Lua theme colours into their Odin mirrors (`--check` to compare).
- `scripts/check-ui-parity.py`: no screen drops an action it had at 0.26.1 (in `./build.sh test`).

## Known implementation constraints

- Native font ids keep the size kind in 2 bits (`font_id_split`, `id & 3`): new sizes and a
  medium weight need a wider id layout in `src/font.odin` and matching sets in `fonts_apply`.
- `src/uilua/w15_themes_polish_test.odin` requires `line_strong` ≥3:1 as an outline. The user
  dropped that rule: fields move to `border_input`; focus stays ≥3:1; text stays ≥4.5:1.
- Theme values are mirrored in `src/theme.odin` and `src/core/term_palette.odin` and checked by
  `cd web && npm run check`; change all three together.

## Status (2026-12-17)

Integrated on `feat/polish-v2-int` (foundation + Settings, Jobs, Launch, Desk lanes), each lane
reviewed (Opus, medium) with findings fixed. Before/after captures: `~/Documents/Deckhand-UX-Review/polish-v2/index.html`
(local only; fixture data).

Waiting on the user:
- New bundled theme names (Standard, a Deckhand signature look) extend `set_theme` (API change).
  Until then Graphite carries the Standard look.
- Jobs: the inline editor stacks steps above the settings (was side by side).
- Desk: hide the tab strip for a single tab? (kept: "never hide tabs that exist"; scenes click it).
- Desk: first session row at ~166 px (target 140 needs search + Sessions header in one row).

Follow-ups:
- Settings pages: Install rules, Setup templates, Agent Access and a skill's More rows now use kit
  groups and setting rows like Instructions. IDE chrome: labels, selection and empty state done; its
  checkout row (Changes, worktrees) is still a second header band. Not yet polished: harness
  summaries on the Settings overview still break mid-phrase.
- Mode track under a narrow header stretches full width (Desk).
- CoreText face table never shrinks; it now warns once when full (title/display sizes fill it faster).
- Tooling: the hidden live preview may not redraw after a Lua save or resize (relaunch per shot);
  capture checks for the IDE outline (`details/symbol:1`) and the phone Tools screen are stale at v0.26.1.
- A JSON Schema of the UI API generated from `ui/api.lua`'s sources (user question).
- Replace `docs/programmable-ide/DESIGN-STANDARD.md` with this standard once the user accepts the look.
