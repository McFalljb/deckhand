# Settings › Harnesses: one page per harness · design spec

Status: **proposal for approval** (phase 1, no product code). Lane `feat/ux-harnesses`, base `4e37e6e1`.

**The request.** Give Settings › Harnesses the same treatment as Instructions and the Tool library
([AGENT-SETUP-DESIGN.md](AGENT-SETUP-DESIGN.md)). Show one clear page per harness: its accounts,
the instructions it gets and the tools it gets, with links into the Instructions stack and the
Tool library. Make everything easy to edit, and assignable globally or per project.

**Recommendation in one line.** Turn Harnesses into an **overview** (one row per harness, with
its status) plus five **subpages** (Harnesses › Claude Code), using the existing Settings subpage
mechanism. Each page is one new component, `deckhand.harness`, built from code that moves out of
`settings.lua` and from existing components mounted with a harness placement. The core changes are
small and grow-only: per-account sign-in state, a prompts count, and optionally one command to
set the model and thinking level. **Per-project harness settings don't exist in the core.** This
spec shows what each project uses today, and proposes per-project defaults as their own lane (Q3).

---

## 1. What exists today, per harness

| | **pi** | **Claude Code** | **Codex** | **Antigravity (agy)** | **Copilot** |
|---|---|---|---|---|---|
| **Accounts** | None in Deckhand. pi signs in to providers itself (`/login`, GUIDE l. 2307) | Config folders (`CLAUDE_CONFIG_DIR`), found by scan or added. `add_/rename_/remove_claude_account`, `set_claude_account_default` (`command_table.odin:318-321`) | Codex homes (`CODEX_HOME`): the same four commands with `harness=codex`. The list is hidden while Codex isn't installed (`ui_view.odin:2909`) | agy profiles, shared with pi's antigravity extension (`accounts.json`). `add_/rename_/remove_antigravity_account`, `set_antigravity_account_default` (`command_table.odin:322-325`). There are 4 sign-in methods (`agy_accounts.odin:86-87`) | None. Copilot signs in itself, and Deckhand never writes `~/.copilot` (GUIDE l. 2060) |
| **Sign-in state** | none | none shown | One harness-wide **Signed out** badge from `codex login status` (`ui_control_plane.odin:408`). The core keeps one answer per account (`codex.odin:884`), but it isn't shown | Known per account (`Agy_Account.sign_in`, `agy_accounts.odin:78-84, 97`), **not projected**. You sign in with `/antigravity login <name>` in a pi tab | none |
| **Which account new tabs use** | n/a | The project's last used account, else the chosen default, else the last used, else the shell's (`claude_accounts.odin:457-470`) | same | The chosen account, else the last used, else the default (`:462-465`) | n/a |
| **Default model / thinking** | No setting of its own. Both are parsed from the launch flags (`--model p/id[:level]`, `--thinking`) by `harness_flag_summary` (`harness_flags.odin:238-263`), and shown **read-only** in Project settings (`project_settings.lua:80-81`) | `--model`, `--effort` in flags | `--model`, `-c model=`, `-c model_reasoning_effort=` in flags | `--model`, `--effort` (`agy.odin:109`) | `--model`, `--effort` |
| **Install / update** | Status row: version, the Deckhand integration, recommended packages behind **Checks** (`settings_registry.odin:171`, `settings.lua:639-662, 813-826`). Install and Update are in the Setup sheet only (`setup.lua:38-60`) | Status row: version, plugin, plan badge (`ui_view.odin:2189-2195`), **Update available** | Status row: version only | Status row + **Install agy… / Update agy…** (`install_agy`, `command_table.odin:244`; `settings.lua:660-661`) | Status row: version and plugin (min 1.0.119) |
| **Launch options** | **Default flags…** (`set_harness_flags`, `command_table.odin:141`) and **7 extension switches** (`set_pi_extension`, `settings_registry.odin:172-178`) | **Default flags…**, **Skip permissions in new tabs** (`set_claude_default_flags`), two **usage** switches (`set_claude_usage`) (`settings_registry.odin:184-187`) | **Default flags…**, **Full access in new Codex tabs** (`:191-192`) | **Default flags…** (`:195`) | **Default flags…** (`:197`) |
| **Overlays** | Settings › Harnesses › **Harness overlays**: mod- or user-proposed minimum versions and install/update commands, with Approve, Reject and Remove (`settings_overlays.lua`, `command_table.odin:444-447`). Shared by all five, filtered by `harness` | ← | ← | ← | ← |
| **Instruction mode & files** | `pi.md`. Order: native, project, shared, addition (`harness_caps.odin:141`) | `CLAUDE.md`. Reads its own `CLAUDE.md`, `CLAUDE.local.md` and `.claude/CLAUDE.md` (`:143`) | `codex.md`. Reads project `AGENTS.md` and `AGENTS.override.md` (`:144`) | `agy.md`. Reads `GEMINI.md` (`:145`) | `copilot.md`. Reads `.github/copilot-instructions.md` (`:146`) |
| **Tools (capability rows)** | Every kind: create, edit, turn on per project, applies on **reload**. No MCP client (`harness_caps.odin:157-163`) | Skills and Crew apply live. Prompts need a restart. Plugins and MCP are the user's (`:166-172`) | Skills need a restart. Crew can only be turned on per project. Prompts can only be listed. No extensions. MCP is the user's (`:174-180`) | **"agy uses one shared profile · the same in every project"**. Skills: list + restart. Crew: list only. No prompts or extensions (`:182-188`) | Skills and Crew can be turned on per project (plugin dir), with a restart. No prompts or extensions (`:189-195`) |
| **Listed, read-only** | — | Plugins, MCP servers per account (`ui_control_plane.odin:714-719`) | Plugins, MCP from `config.toml` (`:720-739`). MCP is drawn under the Codex card by a special case (`settings.lua:834-837`) | — | — |
| **Mac vs browser** | Add, Make default, Reveal, flags, switches, Install and the instruction mode are **User_Here**: at the Mac only (`settings.lua:392-393, 414-416`; `command_table.odin:20`). Rename and Remove are **User**, so a paired browser may use them. Labels with `/ \ @` and every path are withheld (`ui_view.odin:2183-2190, 2930`). Flag values never reach a browser: only `flag_count` (`ui_host_bridge.odin:866-885`). **Reload all pi tabs** and **Restart all Claude tabs** work from the web (`settings.lua:563`) | ← | ← | ← | ← |
| **Commands & entry points** | Palette: **Default pi flags…** (`ui_palette.odin:160`). Focus targets `settings:<h>_default_flags` and `settings:<h>_accounts` (`commands.odin:1038`). Palette **Add … account…** (`ui_palette.odin:181-183`) → `Set_Focus`. Native `<h>_account_add` (folder picker, `actions.odin:460-470`). `harness_capabilities` (`command_table.odin:464`) | + `claude_restart_changed` | + the same with `harness=codex` | + `install_agy` | — |

**Elsewhere today.** Project settings › Session defaults shows Default harness, account, model,
thinking and flags. **Compare defaults** mounts its matrix inside Harnesses (`settings.lua:863, 882`;
`project_settings.lua:34-109`). Setup templates (`templates.lua`) store a harness and a model but
only affect tool resolution, not launches (`setup_templates.odin:183`). The harnesses' own config
files are under Sessions & files › Configuration files (`settings_files.odin:711-797`).

**Three facts that shape the design**

- **H1. There are no per-project harness settings.** `Project` has no harness, account, model or flags
  field (`sessions.odin:31-53`), and neither does any store. "Per project" today means: the account
  that project last used (implicit, `claude_accounts.odin:461`), the project's instruction files,
  catalog tool on/off (Agent setup), and the harness's **own** project files (`.pi/settings.json`,
  `.claude/settings.json`, `settings_files.odin:728-774`).
- **H2. "Default" model and thinking are views of a raw flags line.** Changing them means editing
  `--model …` in **Default flags…**. There's no picker, and the browser sees "Private launch settings".
- **H3. "Default harness" isn't a setting.** It's the last harness used (`set_last_harness` is
  Internal, `command_table.odin:62`), yet Project settings labels it **Global**.

## 2. Confusions and gaps

Evidence: `polish-report/after/native/settings-harnesses__study06-{dark,light}__1440x900.png` (H-shot),
`agent-setup/r1/after/native/project-settings__study06-dark__1440x900.png` (P-shot). H-shot was taken
before agent setup: its **Crew & Subagents** and **Skills** links are gone now, and the rest still holds.

| # | What confuses | Evidence | Fix (§3) |
|---|---|---|---|
| C1 | **The page opens on 8 Claude accounts.** Every "… accounts" card is sorted above every harness card (`settings.lua:800-806`), so Claude's version, plugin, switches and flags sit screens away from its accounts. Codex is cut off at the fold | H-shot: "Claude Code accounts" fills the page, and "Codex accounts" is clipped at the bottom | One page per harness. Accounts are its first section, and a count shows on the overview |
| C2 | **No overview.** The only summary is the line "pi, Claude Code, Codex, Antigravity and Copilot" (`:859-860`). You can't see which harnesses are installed, signed in or out of date without scrolling everything | H-shot: no status above the fold | (a) An overview with one status row per harness |
| C3 | **"Default" means two things.** One account is *named* Default, while the **✓ Default** badge sits on another. Neither is necessarily what the next tab uses, because the project's last account wins first (H1) | H-shot: "Default" row, and "Studio ✓ Default" | The badge reads **Used for new tabs**. Each project line says what it uses and why |
| C4 | **You can't edit model or thinking** (H2). Project settings shows "Harness default" next to a **Harness** badge: two meanings of "harness" | P-shot: "Default model · Harness default · [Harness]" | A **Model** menu and **Thinking** choices on the page (Q2) |
| C5 | **"Default harness · Global" is wrong** (H3) | P-shot | "Listed first in New session: the last one you used" |
| C6 | **The page doesn't show what the harness gets.** The instruction mode lives in Settings › Instructions and in Compare defaults. Tool counts are in the matrix only. agy's "one shared profile" note is visible only in the Tool library | H-shot: no instructions or tools on the page | **Instructions** and **Tools** sections on every page, linked into both screens |
| C7 | **Install and update are spread over 4 places:** the status badge, the **Checks** disclosure, the **Setup checklist…** sheet (the only Install/Update for pi, Claude Code, Codex and Copilot) and the **Harness overlays** subpage | `settings.lua:639-662`, `setup.lua:38-60` | One **Install & updates** section per page that runs the same checklist items |
| C8 | **An Antigravity account can't be fully added.** The form has no sign-in method or GCP project/location. The command takes them (`command_table.odin:322`), and v0.25 had them (`ux-v025 src/ui_settings_sections.odin:436-500`). **This v0.25 function has no home today** | `settings.lua:417-431` | The add form gets **Sign-in method**, plus GCP fields for Gemini Enterprise |
| C9 | **Sign-in is invisible.** The badge is harness-wide and Codex-only. agy's per-account state exists but isn't projected. How to sign in lives in registry hint text only | `ui_control_plane.odin:408`; `settings_registry.odin:189, 194` | Each account row shows its sign-in state and a **Sign in…** action that names the way |
| C10 | **Words:** "Default flags…", "Harnesses & Accounts" (tooltip), "Scan again", "Checks", "MCP servers (user)", "Environment default", "Not reported" | `settings.lua:953`; registry | §3f |
| C11 | **Compare defaults** draws a third layout of the same data (tabs, then rows), and it's hidden on phones (`settings.lua:862`) | `project_settings.lua:34-109` | The overview *is* the comparison. The matrix is removed |
| C12 | **pi's 7 extension switches** are both on the pi card and in Tool library › Extensions ("On for new pi tabs", `agent_setup.lua:196`), with different words | registry 172-178 | One list on the pi page with the Tool library's words. Both places use the same command (Q4) |
| C13 | v0.25 counted updates on the Harnesses rail ("1 update", `sp_nav_note`, `ux-v025 src/ui_settings_page.odin:1317`). The Lua rail doesn't | — | A rail badge: **1 update** |

## 3. Proposed UI

**Navigation.** Harnesses gets five subpages, `pi`, `claude`, `codex`, `agy` and `copilot`
(`PAGES` with `parent = "harnesses"`). They're searchable and deep-linkable, and their header
reads **‹ Harnesses**, as Templates and Overlays do today. Each subpage mounts
`deckhand.harness` (placement = harness id). Search results for registry rows land on their
harness's page: `place()` already knows each row's `card`.

### (a) The overview

```
┌ Settings / Harnesses ───────────────────────────────────────────────────────────── Global ┐
│ The coding agents Deckhand starts. Choose one to manage its accounts, defaults,          │
│ instructions and tools.                                        [Setup checklist…]        │
│ ┌──────────────────────────────────────────────────────────────────────────────────────┐ │
│ │ π  pi            ✓ 0.68.1                      Signs in inside pi                  › │ │
│ │    Model sonnet-4.6 · high · Instructions: Add to shared · 14 tools                  │ │
│ ├──────────────────────────────────────────────────────────────────────────────────────┤ │
│ │ ✳  Claude Code   ✓ 2.1.4  ⬆ Update available   8 accounts · Studio for new tabs    › │ │
│ │    Model: Claude Code's own · Instructions: Nothing extra · 12 tools · Max plan      │ │
│ ├──────────────────────────────────────────────────────────────────────────────────────┤ │
│ │ ⌘  Codex         ✓ 0.170.0  ⚠ Work: not signed in   2 accounts · Work for new tabs › │ │
│ ├──────────────────────────────────────────────────────────────────────────────────────┤ │
│ │ ◆  Antigravity   – Not installed     [Install agy…]  1 account                     › │ │
│ ├──────────────────────────────────────────────────────────────────────────────────────┤ │
│ │ ⧉  Copilot       ✓ 1.0.120                     Signs in inside Copilot             › │ │
│ └──────────────────────────────────────────────────────────────────────────────────────┘ │
│ Listed first in New session: pi (the last one you used)                                 │
│ More:  Setup templates ›   Install rules (1 waiting) ›   Tool library ›   Instructions › │
└──────────────────────────────────────────────────────────────────────────────────────────┘
```

- Each row is a `k.list_row` in one `k.card`. The status pills (`k.status`, glyph + text) are
  **Installed ‹version›**, **Not installed**, **Update needed**, **Update available**, **Not checked**,
  **‹account›: not signed in**. The whole row opens the page.
- A row is a summary only. The single action on it is **Install agy…**, as today. The rail shows
  **N update(s)** beside Harnesses (C13).

### (b) One harness page (Claude Code shown)

```
┌ ‹ Harnesses   Settings / Claude Code ─────────────────────────────── Global + Harbor ┐
│ ✳ Claude Code   ✓ Installed 2.1.4  ⬆ Update available  Max plan        [More ▾]      │
│ Runs `claude` in a terminal tab with Deckhand's plugin.                              │
│                                                                                      │
│ ACCOUNTS · 8                                     [Find accounts again] [Add account ▾]│
│   Studio        Used for new tabs · Subscription                     [Sign in…]  ⋯   │
│   Default       Your shell's account · can't be removed                          ⋯   │
│   Work          Subscription · Harbor uses this one (last used here)             ⋯   │
│   … 5 more                                                          [Show all]       │
│   New tabs use the account the project used last, else "Used for new tabs".         │
│   ⋯ Rename · Use for new tabs · Start a tab with this account · Open its settings    │
│     files · Reveal in Finder · Remove…                                               │
│                                                                                      │
│ DEFAULTS FOR NEW TABS                                       Tabs you start, not agents'│
│   Model        [ Claude Code's own ▾ ]   (field: opus, sonnet, a full model id…)      │
│   Thinking     ( Default | Low | Medium | High | Max )                               │
│   Skip permission prompts                                                 ( off )    │
│   Show plan usage in the status line                                      ( on  )    │
│   Check plan usage in the background                                      ( on  )    │
│   Launch options   --permission-mode plan · 2 options                     [Edit]     │
│                                                                                      │
│ INSTRUCTIONS                                                [Open Instructions ›]    │
│   Claude Code gets  ( Nothing extra | Add to shared | Replace shared )              │
│   ▤ CLAUDE.md  Claude Code only · ~/Deckhand/instructions/CLAUDE.md   (not sent) [Edit]│
│   ▸ What Claude Code receives in Harbor                                              │
│       1 CLAUDE.md          Read by Claude Code itself                                │
│       2 AGENTS.md          Shared           Sent by Deckhand                         │
│       3 Harbor AGENTS.md   This project     Sent by Deckhand                         │
│       4 CLAUDE.md          Claude Code only Not sent: "Nothing extra" is chosen      │
│                                                                                      │
│ TOOLS                                          [Open in Tool library ›] (Claude Code)│
│   Skills 9 · Crew 4 · Prompts 3 · in Harbor: 14 on                                   │
│   Skills and Crew apply at once · prompts and CLAUDE.md need a restart              │
│   Plugins · managed by Claude Code     github-pr (Studio) On · linear (Work) Off     │
│   MCP servers · managed by Claude Code github · stdio (Studio)   [Open settings file]│
│   Setups for Claude Code: 2 ›                                                        │
│                                                                                      │
│ INSTALL & UPDATES                                                                    │
│   Claude Code 2.1.4 → 2.1.9   `npm i -g @anthropic-ai/claude-code`                   │
│                                            [Copy command] [Update]                   │
│   Deckhand plugin          Built in                                                  │
│   Install rules            1 waiting for review ›                                    │
│   Running tabs             [Restart all Claude Code tabs…]          [Check again]    │
│                                                                                      │
│ FILES   Claude Code's configuration files ›  (settings.json, per account)            │
└──────────────────────────────────────────────────────────────────────────────────────┘
```

- **Accounts.** The existing `accounts()` code moves out of `settings.lua:388-475`, keeping its form
  states (add, rename, remove confirm), with these changes. **Add account ▾** is a `k.menu`:
  **Choose a folder…**, **Type a folder path…**, and for agy **New profile…**. The agy form gains
  **Sign-in method** (Google account / Gemini Enterprise / Gemini API key / Agent Platform) and, for
  Enterprise, **GCP project** and **GCP location** (C8). **Sign in…** on a row starts a tab of that
  account (`new_claude_tab {account, harness}`) for Claude Code and Codex. For agy it tells you how:
  "In a pi tab: /antigravity login work" [Copy]. More than 5 accounts fold behind **Show all**.
- **Defaults.** **Model** is a menu built from pi's model list for pi (`choices.models`, already
  loaded for Atlas). For the other harnesses it's a field. **Thinking** offers that harness's levels.
  Both write through Q2's command, and stay read-only text with **Edit launch options** if Q2 is
  declined. **Launch options [Edit]** is today's `save_field` for `set_harness_flags`. The switches
  are today's registry rows, rendered by the same `control()`.
- **Instructions** mounts `deckhand.instructions` with the new placement `harness:<id>`. It shows that
  harness's mode row, its file (Edit/Create in place, through the Document Service editor
  already in `instructions.lua`) and the folded "What X receives" plan for the focused project.
  **Open Instructions ›** opens the whole stack with this harness selected.
- **Tools.** The counts come from `settings.harnesses[].global_tools/project_tools`. The
  capability lines come from `tools.caps` (`ui_view.odin:2326-2341`): the `apply` word and the
  `note`. Antigravity shows its note verbatim: **"agy uses one shared profile · the same in every
  project"**. **Open in Tool library ›** opens Settings › Tool library with the Harness chip set
  (placement `tools:all:<id>`). The plugin and MCP lists are today's `integrations()`, and Codex's
  MCP joins its page without a special case.
- **Install & updates** mounts `deckhand.setup` with placement `harness:<id>`: only this harness's
  checklist items, with the same **Copy command** / **Install** / **Update** / **Check again** and
  `install_agy`. Install rules links to the overlays subpage with a count for this harness.
- **More ▾** (header): **Setup checklist…**, **Reload all pi tabs** (pi), **Restart all Claude Code
  tabs…** / **Restart all Codex tabs…**.

**What differs by harness** (sections not listed are as above)

| | Accounts | Defaults | Tools note | Install & updates |
|---|---|---|---|---|
| pi | "pi signs in to providers itself: `/login` in a pi tab." No list | Model menu (pi's models), Thinking off…xhigh, Launch options. **Deckhand's pi extensions**: the 7 switches with the Tool library's words (Q4). "pi binary for jobs" stays in Job defaults, linked | "Every kind · changes apply on reload" | pi, the Deckhand integration, recommended packages, Antigravity (through pi) → link |
| Claude Code | as shown | as shown | as shown | as shown |
| Codex | Codex homes. "Sign in on Codex's screen in its first tab." Per-account sign-in state | Model field, Reasoning effort, **Full access in new Codex tabs**, Launch options | "Skills and prompts at start · MCP servers are Codex's own" | Codex. More ▾ **Restart all Codex tabs…** (`claude_restart_changed {harness: codex}`) |
| Antigravity | agy profiles, shared with pi. Sign-in method per row. Keychain note on the keychain account. Models count | Model field, Effort, Launch options | **agy uses one shared profile · the same in every project** | agy + **Install agy… / Update agy…** |
| Copilot | "Copilot signs in itself, in its first tab." No list | Model field, Effort, Launch options | "Skills and Crew through Deckhand's plugin · restart to use" | Copilot, its plugin |

### (c) Project overrides

**The core has no per-project harness settings (H1).** This lane changes no launch policy. It
makes the existing per-project facts visible and editable where they already live:

```
Harness page, when a project is focused (one line per section):
  Accounts      Harbor uses Work · the account it used last            (read-only)
  Defaults      Harbor uses these · no project settings for harnesses  (read-only)
  Instructions  Harbor AGENTS.md · CLAUDE.md                [Edit]    (project files: editable)
  Tools         14 on in Harbor                [Open Harbor's tools ›] (catalog: editable)

Project settings › Session defaults (project_settings.lua, simplified):
┌ Session defaults · Harbor ──────────────────────────────────────────────────────────┐
│ Harness      pi · listed first in New session (the last one you used)  [New session…]│
│ Account      Claude Code: Work (used last here) · Codex: Your shell's   [Accounts ›] │
│ Model        pi: sonnet-4.6 · high · same for every project            [pi defaults ›]│
│ Launch opts  pi: 2 options · same for every project                    [pi defaults ›]│
│ Instructions & tools  (deckhand.agent_setup, unchanged)                             │
└─────────────────────────────────────────────────────────────────────────────────────┘
```

Proposed follow-up lane (Q3): a grow-only `set_project_harness {project_id, harness, account?,
model?, options?, clear?}` (User_Here). It would be stored per project folder, and launches would
read it before the global defaults (the account pick gains one first step at
`claude_accounts.odin:461`). The same rows then get **This project ( Same as everywhere | Use … )**.

### (d) What replaces what. Nothing is lost.

| Today (file:line) | Action | New home |
|---|---|---|
| Harnesses summary line + **Setup checklist…** (`settings.lua:859-861`; web: `setup_preview`) | Status + setup | Overview rows (a). **Setup checklist…** in the overview header and each page's More ▾ |
| Related **Templates** (`settings.lua:22`) | Setup templates | Overview "More: Setup templates ›". Page Tools: **Setups for X: N ›** |
| Related **Harness overlays** (`:23`) | Overlays subpage | Overview **Install rules ›** + page Install & updates **Install rules ›** (same `settings_overlays`) |
| Related **Compare defaults** + matrix (`:863, 882`; `project_settings.lua:34-109`) | Compare harnesses, set the instruction mode | Overview = comparison. Mode → page Instructions. Matrix placement removed |
| **Manage skills, extensions and agents →** (`:895`) | Open Tool library | Page **Open in Tool library ›** (harness filter) + overview link |
| **Add folder…** (`:408`, native `<h>_account_add`) | Pick a folder | Add account ▾ › **Choose a folder…** |
| **Add account…** form: folder + optional name (`:409, 417-431`) | Type a path | Add account ▾ › **Type a folder path…** (same form) |
| **Create profile…** (agy, `:410`) | New agy profile | Add account ▾ › **New profile…** + Sign-in method + GCP fields (C8, restores v0.25) |
| **Scan again** (`:406`, `rescan`) | Look for accounts | **Find accounts again** |
| Row ⋯ / right-click: **Rename**, **Make default**, **Reveal in Finder**, **Remove…** + confirm (`:441-463`) | Manage an account | Same menu: Rename, **Use for new tabs**, Reveal in Finder, Remove…. New: **Start a tab with this account**, **Open its settings files** |
| **✓ Default** badge, method, models count, Folder missing (`:437-440, 470`) | Facts | **Used for new tabs**, the same facts, + sign-in state |
| Status row: version, **Signed out**, plan, **Update available**, **Checks** ▸, **Install at your Mac** (web), **Install agy… / Update agy…** (`:639-662`), detail line (`:813-826`) | Install state | Page header pills + **Install & updates** (the same items via `deckhand.setup`) |
| pi extension switches ×7 (`settings_registry.odin:172-178`) | `set_pi_extension` | pi page › **Deckhand's pi extensions** (same command; also in Tool library) |
| **Default flags…** ×5 (`settings.lua:599-601`) | `set_harness_flags` | Defaults › **Launch options [Edit]** |
| **Skip permissions in new tabs**, **Full access in new Codex tabs** | `set_claude_default_flags` | Defaults on Claude Code / Codex pages |
| **Show Claude usage…**, **Check Claude usage in the background…** | `set_claude_usage` | Claude Code page Defaults |
| **Plugins**, **MCP servers (user)**, Codex MCP (`:637-638, 834-837`) | Read-only lists | Page Tools: "Plugins / MCP servers · managed by X" |
| Search hits on any harness row (`:691-711`) | Jump | Land on that harness page with the row highlighted |
| `settings:<h>_accounts`, `settings:<h>_default_flags`, `claude_status_settings` (`commands.odin:1038`; `settings.lua:1020`) | Deep links | That page + section. Also fixes PARITY-ACTIONS rows 122-126 ("opens the last-used section") |
| Palette **Default X flags…**, **Add X account…**, **Skip permissions** (`ui_palette.odin:156-183`) | Palette | Unchanged; they land on the page |
| Location bar **What's applied to this tab › Edit flags…** | Edit defaults | Lands on the page's Launch options |
| Project settings: Default harness / account / model / thinking / flags rows (`project_settings.lua:76-82`) | Read + links | (c): honest sources, links into the harness page |
| Sessions & files › **Reload all pi tabs**, **Restart all Claude tabs** (`settings_registry.odin:164-165`) | Running tabs | Unchanged there; also in page More ▾ |
| Configuration files › harness groups (`settings_files.odin:711-797`) | Open harness files | Unchanged; page **Files ›** opens it filtered to the harness |
| Setup sheet accounts (`setup.lua:100-150`) | First-run accounts | Unchanged |
| v0.25: agy method/GCP form, "N updates" on the rail, per-account settings files | — | C8 form, C13 badge, ⋯ **Open its settings files** |

### (e) Web and phone

- **Authority doesn't change.** A paired browser sees every section. Controls whose command is
  User_Here stay visible and **disabled**, with **"At your Mac · ‹host›"** once per section (the
  `k.feedback kind="mac"` row used today, `settings.lua:415`). These are: Add account, Use for new
  tabs, Reveal, Sign in…, Model, Thinking, Launch options, switches, the instruction mode and Edit,
  Install/Update, Copy command and overlay review. **Rename** and **Remove…** stay available
  (User). **Restart/Reload all tabs** stay available (`WEB_ACTIONS`). Launch options show "2 options",
  never their values. Accounts whose labels hold `/ \ @` and all paths stay withheld.
- **Phone (compact).** The overview is a single list. Tapping a row pushes the page, with
  **‹ Harnesses**. Sections stack, and Thinking choices wrap. The account ⋯ menu is the only row
  action, and rows are 44 pt high. "What X receives" is folded by default. Nothing is hidden on
  compact: Compare defaults, today's one desktop-only control, is replaced by the overview.

### (f) Plain-language labels

| Today | Proposed | Help text where needed |
|---|---|---|
| Harnesses & Accounts (tooltip, GUIDE) | **Harnesses** | |
| Manage accounts and defaults for new agent tabs. | "The coding agents Deckhand starts. Choose one to manage its accounts, defaults, instructions and tools." | |
| Default flags… | **Launch options** · [Edit] | "Added before a tab's own options each time you start one. Never an agent's." |
| Harness default / Not reported (model) | **‹Harness›'s own setting** / **Not set** | |
| Make default · ✓ Default | **Use for new tabs** · **Used for new tabs** | "A project keeps the account it used last." |
| Environment default | **Your shell's account** | "What plain `claude` uses in your terminal." |
| Add folder… / Add account… / Create profile… | **Add account ▾**: Choose a folder… · Type a folder path… · New profile… | "Adding a folder doesn't sign you in." |
| Scan again | **Find accounts again** | |
| Signed out | **Not signed in** | + how to sign in |
| Checks ▸ | **Details** | |
| Not installed · Update available · too_old | **Not installed · Update available · Update needed** | "Needs ‹min› or newer." |
| Harness overlays | **Install rules** | "Minimum versions and install commands added by you or a mod." |
| Compare defaults | (removed: the overview) | |
| Skip permissions in new tabs | **Skip permission prompts in new tabs** | "Claude Code acts without asking. Tabs you start only." |
| Show Claude usage (wraps your status line) | **Show plan usage in the status line** | |
| Check Claude usage in the background (starts claude briefly) | **Check plan usage in the background** | "Starts claude briefly; never sends a prompt." |
| Plugins / MCP servers (user) | **Plugins · managed by ‹harness›** / **MCP servers · managed by ‹harness›** | "Change them in ‹harness›. Listed, not tested." |
| Inherit / Append / Replace | **Nothing extra / Add to shared / Replace shared** | as Instructions |
| Default harness · Global | **Listed first in New session** · "the last one you used" | |

## 4. Build plan

| Phase | Files | Change |
|---|---|---|
| A · core, grow-only (S) | `src/core/ui_view.odin` | Per-account `sign_in` for agy (`Agy_Account.sign_in`) and Codex (`codex_login_state(account)`: a cached read that starts no process), **local scope only**. Add `"prompts"` to the `global_tools`/`project_tools` counts (`:2176`) |
| A2 · core, optional (S) — Q2 | `harness_flags.odin`, `command_table.odin`, `command_schema.odin` | `set_harness_model {harness, model, thinking}` (User_Here): rewrites only the model and thinking words of the saved line using `flag_key`, checked by the harness's rule, so the other options are kept. Round trip: set then read back through `harness_flag_summary` |
| B · UI (M) | **New** `ui/deckhand/components/harness.lua` (`deckhand.harness`): moves `accounts`, `account_form`, `account_args`, `integrations`, the status row and the flags field out of `settings.lua` (≈ −330 lines there). `settings.lua`: 5 subpages, overview, target→page mapping, rail badge. `instructions.lua`: placement `harness:<id>`. `agent_setup.lua`: placement `tools:<kind>:<harness>` presets the chip. `setup.lua`: placement `harness:<id>`. `project_settings.lua`: remove the matrix branch, honest sources (c) | §3. Only `ui.kit` primitives (`list_row`, `card`, `section`, `status`, `menu`, `field`, `feedback`, `toolbar`); no new IR kinds |
| C · docs (S) | `docs/GUIDE.md` (Harnesses & Accounts l. 2745-2790, Claude accounts l. 1726-1750, Antigravity accounts l. 1752+, Copilot l. 2067-2068), `PARITY-ACTIONS.md` rows 119-127 | The GUIDE test checks every action is documented |

No change to `src/holder*` or `src/trust` (no `HOLDER_REV` bump). `schema/released-v1.json` only
grows, and only with A2. The registry (`settings_registry.odin`) is unchanged: its `card` field
already names each row's harness.

**Tests** (AGENTS.md rules 3, 4, 8)

- **uilua**: a new `src/uilua/harness_page_test.odin`, plus updates to `waveb_settings_test.odin`:
  1. **Nothing lost:** every (command, label) pair reachable from today's Harnesses section, matrix
     and status rows is reachable from the overview plus the five pages. The list is taken from
     the current tree before the change. Show that it fails when one row is dropped.
  2. **Partition law:** the registry `.Agents` rows across the five pages are disjoint and their
     union equals the registry list. Every page shows only its own harness's rows.
  3. **Web sweep:** every node that dispatches a User_Here command is disabled, and its section has
     "At your Mac · host". Rename and Remove stay enabled. No path and no flag value appears.
  4. **Deep links:** each `settings:<h>_accounts` / `_default_flags` target opens page `<h>` with
     that section highlighted.
  5. **Copy lint:** the rendered text has no "Default flags", "Harnesses & Accounts", "Scan again"
     or bare "Inherit".
  6. **agy add form:** each method produces the exact `add_antigravity_account` args, and Enterprise
     without a GCP project is refused in the form.
- **Core (A/A2):** a projection golden for `sign_in` (local vs browser scope). For A2: a
  round-trip law over every harness × {model set/cleared} × {thinking set/cleared}, where the
  other options are unchanged and a refusal leaves the line unchanged. Update `tests/command-codec`,
  `tests/authority/matrix.golden` and the API schema tests.
- **Web:** `web/tests/uitree.test.ts`: overview → page → back on compact, with focus returning to the row.
- **Scenes:** `tests/scripts/settings.txt`, `claude-accounts.txt`, `agy-accounts.txt`,
  `harness-setup-*.txt`, `setup-accounts.txt`. Run `./build.sh test`, `./build.sh scenes --changed` and
  `cd web && npm run check`.

**Estimate.** A: about 80 lines, half a day. A2: about 150 lines with tests, half a day. B: new
component about 650 lines, net about +250 after moves, 2–3 days. Tests: about 400 lines, 1 day. C:
half a day. Overall **M**, one worker lane. The Q3 per-project lane would be a separate **M**.

**Risks.** R1: moving `accounts()` must keep the account-form sequencing (`account_form`'s
`seq` guard), because the scenes cover it. R2: the "used here" line must mirror
`claude_account_pick` exactly. It already does, in `ui_cp_harnesses` (`ui_control_plane.odin:432-458`).
Reuse that, don't recompute. R3: `instructions.lua` fetches plan text in an intent and never
during render. The harness placement must keep that rule.

## 5. Open questions (with recommendations)

1. **Subpages or a list + detail inside one page** (as in the Tool library)? *Recommend subpages
   (Harnesses › Claude Code). Each page is long (accounts, defaults, instructions, tools,
   install), subpages already exist, and they give deep links and search hits for free.*
2. **Make model and thinking editable with a small core command (A2)**, or keep them read-only with
   **Edit launch options**? *Recommend A2. It's the main "easily editable" ask, it's grow-only, and
   it rewrites only those words of the line.*
3. **Per-project harness settings** (account, model, launch options) don't exist. Add them in this
   lane, as a follow-up lane, or not at all? *Recommend a follow-up lane with
   `set_project_harness`. This lane shows what each project uses today and why, and edits only
   what's already per project (instruction files, tools).*
4. **pi's extension switches**: keep them on the pi page as well as in the Tool library? *Recommend
   both. It's one command with one meaning ("On for new pi tabs") and the same words in both
   places. It's pi's most-used setting.*
5. **"Listed first in New session"**: keep it as the last harness used, or make it a real setting?
   *Recommend keeping last used, labelled honestly. A real default is a core change with no
   request behind it yet.*

## 6. Approved contract addendum (supersedes §3c and Q3)

Both commands are `User_Here` (this Mac only), return the usual `ok` or error, and accept
`harness` = `pi | claude | codex | agy | copilot`.

- `set_harness_model {harness, model, thinking}` replaces **both** strings in the global flags
  line. Send the current other value when editing one; `""` clears. Other options survive.
  Like other global settings, this has no ledger change or Undo.
- `set_project_harness {project_id, harness, field, value?}` edits one local project setting.
  `field` = `account | model | thinking | flags`; `value` is a string (account row `id` for
  Claude Code, Codex or agy; a model id; a thinking level; or a launch options line).
  Omitted or empty value = Use default for that field. `field:"all"` with no value resets
  this project's choices for that harness. Changes are undoable. Project options replace
  global options; model and thinking are independent (use their fields, not the options line).
  Project > global > last used, where applicable. Removing a referenced account is refused
  with the project names; offer Use default in those projects.

Additive fields in `settings` (no change to `default_flags` or `flag_defaults`):

- `undo:{change_id:number, area:string}` mirrors `tools.undo`. Offer **Undo** for
  `set_project_harness` when `area == "harnesses"` and `change_id > 0`; send `ledger_undo`
  with that id on the Mac. After undo the pair is `0`, `""`.
- Local only: `codex_accounts[].sign_in` = `unknown | asking | signed_in | signed_out`,
  `agy_accounts[].sign_in` = `no | yes | keychain | key | adc` (`no` = no saved sign-in
  detected, not proof of sign-out).
- `harnesses[].global_tools.prompts` and `.project_tools.prompts`: counts like `skills`.
- `harnesses[].projects[]`: `{project_id:number, name:string, account:string, account_source,
  model_source, thinking_source, flags_source, flag_count:number, model?, thinking?, flags?}`.
  Values are effective, `account` a display label (empty if unavailable or private). Sources
  are `project | global | last_used | harness` (`harness` = its own setting / shell account).
  Only local views get the strings `model`, `thinking` and `flags` (the options line without
  model/thinking); `flag_count` counts these options. Never send paths or flag values to web.

**Unavailable project account.** An unbound implicit account start fails with
`data:{code,project_id,harness}` (`project_account_unavailable` or `project_harness_unreadable`).
The latter also includes Mac-only `data.retry:{type,project_id|session,harness,use_default_for_now:true}`. For the former, offer **Choose account…** (Project settings ›
Harnesses) and **Use default** (`set_project_harness` with `field:"account"`, no value).
For the latter, offer **Open settings** and **Use default for now**: retry the start with
`use_default_for_now:true` (optional boolean on `new_claude_tab`, `new_claude_session`,
`new_chat`, `worktree_session`; this Mac's UI only, only on unreadable settings; never saved).
Explicit accounts and bound conversations keep their identity. Unreadable options alone
(including pi) do not block launch: a terminal note says it started with defaults.

The Mac's bundled `window.last_result` (`p.reply`) carries the refusal's `data` even on
`ok:false`. Each refused implicit start also posts one bell entry in `notifications.items[]`:
`{kind:"error", title, place, code, project_id, harness, …}`. `title` is the error and `place`
the harness name. Use `code` for the recovery buttons above; the bell never carries `retry`.
