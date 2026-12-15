# Agent setup: instructions and tool library · design spec

Status: **proposal for approval** (phase 1, no product code). Lane `feat/ux-agent-setup`, base `40fcc0ad`.

**The request.** Two layers, **Global** and **Project**, for everything. Instructions: the
shared `AGENTS.md` is the base. Each harness can **add to** it, **replace** it or do **nothing**.
A project adds its own on top, and a "What ‹harness› will receive" preview lists the result in
order. Skills, Crew, prompts, extensions, mods and MCP servers each open and edit in place. Each
one shows where it applies (Global or chosen projects, all or chosen harnesses), and you can
assign it from either side. Settings › Tool library is the Global view. The project's **Tools**
tab and **Project settings** show the same view for that project. Together they replace
**All workspace tools** and the extra sidebar link.

**Recommendation in one line.** Build one component, `deckhand.agent_setup`, with a
`scope = global | project` setting. Back **Projects** with the catalog's activation for every
kind. That store already exists. Add one batch command for it, and make launches **honour**
it (gap G1, the one material core change).

---

## 1. The current model in the core, by kind

| Kind | Stored | Scopes | Harness targeting | Per-project on/off | Who may edit | Commands |
|---|---|---|---|---|---|---|
| **Instructions** | Global: `<notes>/instructions/AGENTS.md`, additions `pi.md`, `CLAUDE.md`, `codex.md`, `agy.md`, `copilot.md`, modes in `overrides.json` (`customization.odin:6-11`, `harness_caps.odin:141-146`). Project: `<proj>/AGENTS.md`, plus the harnesses' own files `CLAUDE.md`, `AGENTS.override.md`, `GEMINI.md`, `.github/copilot-instructions.md` (`tool_catalog.odin:977-980`, `harness_caps.odin:143-146`) | Global + one project file | Per harness: `inherit`, `append` or `replace`. One global mode for each harness, never per project (`customization.odin:2087`). Each adapter has its own layer order (`harness_caps.odin:141-146`) | None. The project file either exists or doesn't | `instructions_set` and `instructions_adopt`: the local user directly, a local agent through the Safety dial. Refused for web, hubs and mods (`customization.odin:372-380`). `instruction_plan` apply: the same rule (`tool_catalog.odin:1120`) | `instructions_get`, `instructions_set`, `instructions_adopt` (`command_table.odin:397-399`), `instruction_plan` (`:467`). Editing goes through Document Service (`doc_open`, `doc_save`) |
| **Skills** | `<notes>/skills/<slug>/SKILL.md` and exports under `<data>/harness-skills/<h>/` (`skills.odin:6-10`). Harnesses' own skills are found read-only until adopted (`customization_skills.odin:80-96`) | **Global only.** A frontmatter `scope_projects` **limits** a skill to projects. There's no project-stored Deckhand skill | `scope_harnesses` (`customization_skills.odin:25-33`) | Catalog `skill:<slug>` Inherit/On/Off (`tool_catalog.odin:323-342`). **Recorded, not delivered** (F1) | `skill_write`, `skill_set_scope`, `skill_adopt` and `skill_trust_*`: Own_Session (local user, or agent via the dial). `skill_graduate`, `skill_remove`, `skill_purge` and `skill_verify`: User_Here (`command_table.odin:375-421, 458`) | `skill_list`, `skill_write`, `skill_graduate`, `skills_inventory`, `skill_set_scope`, `skill_trust_assets`, `skill_adopt`, `skills_adopt_all`, `skills_trust_all`, `skill_remove`, `skill_purge`, `skill_verify`, `adoption_restore` and `adoption_purge` (`:401-402`) |
| **Crew (sub-agents)** | Built-ins `worker`, `reviewer`, `researcher` and `simplifier`. Global `<notes>/instructions/agents/<slug>.md`, project `<proj>/.deckhand/agents/<slug>.md` (`subagent_profiles.odin:6-10`, `command_table.odin:404`) | **Global + project** (`scope`, `project_cwd`) | Frontmatter `harnesses` and `projects` limits (`subagent_frontmatter.odin:33-34`) | Catalog `subagent:<role>` for **built-ins only** (`catalog_sources.odin:31`). Custom profiles have no switch (`tools.lua:567-574`). Recorded, not delivered (F1) | Every write is User_Here (`command_table.odin:405-412`) | `subagent_profiles_get`, `_set`, `_create`, `_clone`, `_delete`, `_archive`, `_purge`, `subagent_adopt`, `subagents_adopt_all` |
| **MCP servers** | **Owned by the harness.** Claude account user settings and Codex `config.toml` `[mcp_servers.*]`: names only (`ui_control_plane.odin:636-667`). Deckhand's own server is added per run (`codex.odin:257`) | Per account (global). A project's `.mcp.json` isn't read | Fixed by its owner (Claude or Codex) | Catalog `mcp:claude:<name>` is `external` with no switch (`catalog_sources.odin:44-50`, `harness_caps.odin:171,179`) | Nobody in Deckhand | None. Read via `get_state` settings `mcp_servers` |
| **Prompts** | Only `defs` in `<data>/tool-catalog.json`, and **no command writes them** (`catalog_sources.odin:16`: "Prompts have no native source"). pi's `prompts/` folder can be edited as files (`settings_files.odin:9, 34`) but isn't catalogued | Def `project` field (global or local) | Def `harnesses`. The capability matrix allows pi and Claude (`harness_caps.odin:159,168,176`) | Catalog. Recorded, not delivered | `catalog_set_activation`: User, not web (`tool_catalog.odin:743`) | No create or edit command |
| **Extensions** | pi's optional extensions from Deckhand's integration (`pi_integration.odin:520-530`). Claude and Codex plugins are listed read-only (`ui_control_plane.odin:636-641`) | Global only | pi extension → pi, plugin → its harness | Catalog `extension:<name>` recorded, but the **real** switch is the global `set_pi_extension` (`command_table.odin:139`, User_Here) for the next pi tabs | `set_pi_extension`: User_Here. Plugins: nobody | `set_pi_extension` |
| **Mods** | `<data>/mods/<id>/` (`mod.toml`, `init.lua`) (`mod_host.odin:7`) | Global: they change Deckhand, not agents | None: "Deckhand mods are not agent tools" (`harness_caps.odin:161,170,…`) | Catalog `mod:<id>` default shows as **On by default** (`tools.lua:83`) but has **no effect**. The real switches are `mod_disable` and `mod_approve` | `mod_reload` and `mod_approve`: User_Here. `mod_disable`, `mod_revert` and `set_mods_paused`: User. `mod_propose`: Anyone (`command_table.odin:394, 428-434`) | `mod_list`, `mod_check`, `mod_reload`, `mod_propose`, `mod_approve`, `mod_disable`, `mod_revert`, `set_mods_paused`, `restart_without_mods` |
| **All catalog kinds** | `<data>/tool-catalog.json` v1: global default plus `workspaces[{key, tools[{id, on/off, origin}]}]` (`tool_catalog.odin:96-124`). Writes go through the ledger and can be undone | Global default + per-project | `Tool_Def.harnesses`, and the capability matrix (`harness_caps.odin:157-195`) | Inherit/On/Off. A lock, a limit, a review, or a harness that can't activate the kind decides first (`tool_catalog.odin:10-21`). Setup templates and Dry Dock recipes write here too | `catalog_set_activation`: User. Refused for web, hubs and mods | `catalog_list`, `catalog_set_activation`, `harness_capabilities` (`command_table.odin:464-466`), `setup_template_*` (`:468-471`) |

**Three facts that shape the design**

- **F1. Project On/Off is a label today.** No launch or export path reads `tool-catalog.json`.
  Its only readers are `catalog_list`, `catalog_set_activation`, the UI projection, setup
  templates and Dry Docks (`rg catalog_load`). `catalog_note_applied` (`tool_catalog.odin:223`)
  is never called outside tests, so the "Loaded" status can't be confirmed. Delivery is decided
  elsewhere: the file limits (skills, Crew), `set_pi_extension` (pi extensions) and the harness's
  own config (MCP, plugins).
- **F2. Where the instruction-plan "Apply" ends up is unverified.** It writes
  `<data>/instruction-plans/<h>/<ws>.md` and evidence (`tool_catalog.odin:1022, 1058-1101`), but no
  launch path that reads those files turned up. Instructions reach agents through `memory_loaded`'s
  `instructions_context`, built from `<notes>/instructions/` (`command_table.odin:371`), and
  through files the harness reads itself.
- **F3. The web is read-only for this whole area.** Every mutation above is refused for a
  browser or a hub. The core already enforces this (`customization_caller_may_mutate`, User_Here).
  A browser can only preview, and open project files through Files (`ui_view.odin:2437-2459`).

## 2. Gaps against the confirmed model

| # | Gap | Smallest change | Type |
|---|---|---|---|
| G1 | Project On/Off and "chosen projects" don't change what agents get (F1) | When a tab starts, filter by `catalog_resolve(workspace, harness)`: the skills export, the Crew export, pi's `-e` extension list and prompts. Call `catalog_note_applied` with the digest so **Loaded** becomes true. No wire or schema change. A limit or lock still wins first | Core, M–L |
| G2 | A Projects checklist or "Add from library…" takes N commands: N ledger changes, and Undo takes back only the last | New command **`catalog_set_activations {changes: ["<project_id>/<tool_id>=on\|off\|inherit"]}`** (project 0 = library default). All or nothing, one ledger change, User, not web. It runs the same rules as `catalog_set_activation` | Core, S, grow-only |
| G3 | Custom Crew profiles have no catalog switch | `catalog_native_defs` lists them: `subagent:<slug>` (global) and `profile:project:<slug>` with `project` set (the ids `tools.lua:572` already uses) | Core, S, grow-only ids |
| G4 | Prompts have no source and no create | Add a native source for pi's `prompts/*.md` and Claude's `commands/*.md`, global and project, as `prompt:<h>:<name>`. Add **`prompt_create {harness, scope, project_id?, name}`** (User_Here, ledger) for an empty `.md`, then edit it in place | Core, S–M, grow-only |
| G5 | MCP has no Deckhand-owned definitions, no project scope and no create | Read-only rows: "Managed by Claude Code · account", and **Open settings file** at the Mac. A Deckhand MCP registry is a separate lane (Q3) | UI only |
| G6 | A pi extension's global switch lives in `set_pi_extension`, not the catalog | Keep `set_pi_extension` as the **library default** (the catalog default already mirrors it, `catalog_sources.odin:33`). A project Off goes to the catalog, and G1 drops that `-e` | UI + G1 |
| G7 | Mods show a catalog switch that does nothing | The mod's detail uses `mod_disable` and `mod_approve`, **Edit files** (Edit UI) and "Applies to Deckhand itself". No Projects or Harnesses control | UI only |
| G8 | You can't create a skill "in this project" | `skill_write op=add` with `scope_projects=<project>`. It already accepts the field (`command_table.odin:376`). The skill is saved in the library and limited to the project (Q2) | UI only |
| G9 | Instructions copy: "Inherit", "native_unmanaged", "excluded", "fresh". The preview text needs a click | New labels (§3f). Fetch the plan text when the page or harness opens, from an intent, never during render | UI only |
| G10 | Each harness's mode shows only behind a pill, one harness at a time | One row per harness, with its own mode control and file | UI only |
| G11 | The resolver's source words (`workspace`, `template`, `restricted`…) are shown raw | Plain copy (§3f) | UI only |
| G12 | Removing `left_tab = inventory` | Keep the value: it opens Settings › Tool library with **Compare projects** on. Nothing is removed from the schema | UI only |

**Persistence and migration.** No migration. `tool-catalog.json` stays v1, and frontmatter and
`overrides.json` are unchanged. One behaviour change: after G1, any project **Off** entries a
user already saved start to take effect (Risk R1).

## 3. Proposed UI

One component, `deckhand.agent_setup` (replaces `tools.lua`), mounted three times: Settings ›
Tool library (`scope=global`), the project **Tools** tab and the **Instructions & tools** section of
Project settings (`scope=project`). Settings › Instructions keeps its own page, `instructions.lua`
reworked. The project view embeds the same layer stack, compact.

### (a) Settings › Instructions: the layer stack

```
┌ Settings / Instructions ──────────────────────────────────────────── Global + Harbor ┐
│ What every agent is told. Write shared rules once; each harness and project can     │
│ add its own on top.                                                                  │
│                                                                                      │
│ 1  SHARED · every harness                                                            │
│    ▤ AGENTS.md   ~/Deckhand/instructions/AGENTS.md · 42 lines             [Edit]     │
│                                                                                      │
│ 2  EACH HARNESS                                                                      │
│    pi           ( Nothing extra | Add to shared | Replace shared )  pi.md     [Edit] │
│    Claude Code  ( Nothing extra | Add to shared | Replace shared )  CLAUDE.md [Edit] │
│    Codex        ( Nothing extra | Add to shared | Replace shared )  codex.md [Create]│
│    Antigravity  ( Nothing extra | Add to shared | Replace shared )  agy.md   [Create]│
│    Copilot      ( Nothing extra | Add to shared | Replace shared )  copilot.md [Edit]│
│    ⚠ Copilot: Replace shared with an empty copilot.md: Copilot gets no shared rules. │
│                                                                                      │
│ 3  THIS PROJECT · Harbor                                    (set per project ›)      │
│    ▤ AGENTS.md   ~/src/harbor/AGENTS.md                                   [Edit]     │
│    ▤ CLAUDE.md   read by Claude Code itself                               [Edit]     │
│                                                                                      │
│ ┌ What [pi ▾] will receive in Harbor ─────────────────── Reload pi to use ─────────┐ │
│ │ 1  ~/src/harbor/AGENTS.md   This project   Read by pi itself                     │ │
│ │ 2  AGENTS.md                Shared         Sent by Deckhand                       │ │
│ │ 3  pi.md                    pi only        Not sent: "Nothing extra" is chosen    │ │
│ │ ⚠ Sent twice? ~/.pi/AGENTS.md has the same text as AGENTS.md: sent once.          │ │
│ │ [Show full text]                                                  [Undo last apply]│ │
│ └───────────────────────────────────────────────────────────────────────────────────┘ │
│ Found in harness files (2)  ›   each: [Copy into shared…] [Copy into pi.md…]         │
│ More ▾  Write the plan for every harness                                             │
└──────────────────────────────────────────────────────────────────────────────────────┘
```

- Each layer gets a number for its order, and the preview lists them in the harness's real
  order (`instruction_order`). Pick the harness from the menu. The preview's text is requested
  when the page opens or the harness changes.
- **Edit** opens the existing Document Service editor (`instructions.lua:77-141`), unchanged.
  A harness file that doesn't exist yet shows **Create**.
- If a harness is set to **Nothing extra**, its file row says "(not sent)" but stays editable.
- "Copy into…" is today's adoption flow, with its preview, archive switch and confirm (`:143-171`).

### (b) Settings › Tool library: the Global view

```
┌ Settings / Tool library ─────────────────────────────────────────────────── Global ┐
│ Tool library                                             [Undo]  [＋ New ▾]         │
│ Everything agents can use, and where each one applies.                              │
│ [All] [Skills 14] [Crew 6] [Prompts 3] [Extensions 5] [Mods 2] [MCP servers 4]      │
│ [⌕ Find by name, file or project…                ] [Filter ▾] [Compare projects]   │
│ ┌ 31 items ─────────────────────────┬────────────────────────────────────────────┐ │
│ │▌⚡ review                          │ SKILL                              Active   │ │
│ │   All projects · All harnesses    │ review                                      │ │
│ │ ⚡ checkout-checklist              │ Check checkout changes and test coverage.   │ │
│ │   Harbor · Claude Code, pi        │ [Edit]  [More ▾]                            │ │
│ │ ⚡ release-readiness  Needs review │                                             │ │
│ │   All projects but 1 · All        │ WHERE IT APPLIES                            │ │
│ │ 💬 reviewer            Built-in   │ Projects  (•) All projects                  │ │
│ │   All projects · All harnesses    │           ( ) Only the projects I choose    │ │
│ │ ▤ ship (pi)                       │   ⌕ Search projects…          11 of 12 on   │ │
│ │   Harbor · pi                     │   ☑ Harbor     On                           │ │
│ │ ⧉ guardrails       pi extension   │   ☐ Lantern    Off for this project         │ │
│ │   All projects · pi               │   ☑ Workshop   On                           │ │
│ │ ⧉ github     Managed by Claude    │   ─ Dock 3     Not allowed: limited in file │ │
│ │   Claude Code · Work · read-only  │                     [Cancel] [Save projects]│ │
│ │ ◇ compact                  Mod    │ Harnesses [All] [pi] [Claude Code] [Codex]  │ │
│ │   Deckhand itself                 │           [Antigravity] [Copilot]           │ │
│ │                                   │                                             │ │
│ │                                   │ Saved in   Library · ~/Deckhand/skills/rev… │ │
│ │                                   │ Limit      None (set in Edit › Sharing)     │ │
│ │                                   │ Protect from agent edits        ( off )     │ │
│ └───────────────────────────────────┴────────────────────────────────────────────┘ │
└─────────────────────────────────────────────────────────────────────────────────────┘
```

- **The row's second line always reads "where · which harnesses".** This is the answer to
  "where does this apply".
- **Projects** writes catalog activation through G2's `catalog_set_activations`, in one ledger
  change. "All projects" is library default **On**, and an unchecked project is **Off for this
  project**. "Only the projects I choose" is library default **Off**, and a checked project is
  **On**. A project ruled out by the file's limit, a lock or a harness that can't use the kind
  shows "─", the reason and a link to the limit.
- **Harnesses** writes the definition: `skill_set_scope harnesses` or `subagent_profile_set
  harnesses`. Where the harness is fixed by nature (a pi extension, Claude MCP, a mod), it's
  read-only text.
- **Edit** opens `tool_editor.lua` in place (Prompt, Profile and Sharing tabs) for skills,
  Crew and prompts. Its Sharing tab becomes **Limit** ("written in the file; travels with it").
- **More ▾**, by kind: Clone…, Reset to default…, Archive…, Restore, Delete permanently…,
  Verify, Trust changed files…, Activate (a draft), Change model…, Why is it on? (the trace).
- **New ▾**: Skill…, Crew profile…, Prompt… (G4). Each form asks **Save to: (•) Library
  ( ) A project ‹Harbor ▾›**.
- **Filter ▾**: harness, "Set differently in a project", "Off by default", "Needs review",
  "Found in harness files" (harness-owned, not yet copied) and "Archived or removed".
- **Compare projects** replaces All workspace tools. It shows a table with items as rows and
  projects and Dry Docks as columns, and "Only differences" is on by default. Clicking a cell
  selects that item and project. Mod row: **Turn off** or **Turn on** (`mod_disable`,
  `mod_approve`) and **Edit files**, with nothing about projects.

### (c) Project view: Tools tab = Project settings › Instructions & tools

```
┌ Harbor › Tools ──────────────────────────────────────────────────────────────────────┐
│ Agent setup · Harbor      [Undo]  [Add from library…]  [＋ New in Harbor ▾]  [⚙ Library]│
│ What agents get in this project. Library items are on or off here; Harbor's own      │
│ items live in this project.                                                          │
│ Harness  [All] [pi] [Claude Code] [Codex] [Antigravity] [Copilot]      Show [All ▾]  │
│                                                                                      │
│ INSTRUCTIONS                                                         What pi gets ›  │
│   1 Harbor AGENTS.md          This project · read by pi itself            [Edit]     │
│   2 Shared AGENTS.md          Library                       [Open in Settings]       │
│   3 pi: Nothing extra         Library                       [Open in Settings]       │
│                                                                                      │
│ SKILLS · 5 on here · 9 in library                                                    │
│   [■] review               Library · on in all projects          Loaded        ⋯     │
│   [■] checkout-checklist   Harbor only                           Reload to use ⋯     │
│   [□] release-readiness    Library · off here                                  ⋯     │
│   [─] migrations           Not allowed here: limited to Lantern                ⋯     │
│ CREW · 3 on here                                                                     │
│   [■] reviewer             Built-in · on in all projects                       ⋯     │
│   [■] harbor-qa            Harbor (in .deckhand/agents)                         ⋯     │
│ PROMPTS · EXTENSIONS · MODS  (same rows)                                             │
│ MCP SERVERS · listed by harnesses                                                    │
│   [■] github               Claude Code · Managed by Claude Code  [Open settings file]│
└──────────────────────────────────────────────────────────────────────────────────────┘
  ⋯ menu: Edit · Use library default · Where else it's on · Why is it on?

┌ Add from library to Harbor ──────────────────────────────────────────────────────────┐
│ ⌕ Find…                  [Skills] [Crew] [Prompts] [Extensions]                      │
│ ☐ release-readiness   Skill · off here                                               │
│ ☐ simplifier          Crew · off here                                                │
│                                         [Cancel] [Turn on 2 in Harbor]               │
└──────────────────────────────────────────────────────────────────────────────────────┘
```

- The switch is a three-way choice, shown as a switch plus "Use library default" in ⋯.
  Default follows the library, **On here**, **Off here**. Everything goes through G2 in one ledger
  change.
- **New in Harbor ▾**: AGENTS.md (when it's missing), Skill (in the library, limited to Harbor;
  see Q2), Crew profile (`.deckhand/agents/`), Prompt (G4).
- In Project settings the same component sits under the section **Instructions & tools**.
  It replaces today's count rows (`project_settings.lua:93-113`). Session defaults stay above it.
- Status words appear only once G1 makes them true: Loaded, Reload to use, Restart to use,
  Not checked. "On here" never claims "Loaded" (DESIGN-STANDARD "Enabled … does not mean loaded").

### (d) What replaces what. Nothing is lost.

| Today (file:line) | Action | New home |
|---|---|---|
| Sidebar **All workspace tools** (`navigation.lua:16`), library header button (`tools.lua:523`), palette (`palette.lua:201`), address (`location.lua:40`), `root.lua:90` | The workspace matrix, counts and filters (All, Projects, Dry Docks, Overrides) | Settings › Tool library › **Compare projects**. Palette "Compare projects' tools". `left_tab=inventory` opens it (G12) |
| Overview › trace picker (`tools.lua:177, 333`) | Trace one tool in every workspace | Detail › Projects checklist (the state per project) + ⋯ **Why is it on?** |
| Overview inspector › **Manage tools →** Inherit/On/Off (`tools.lua:276-318`) | Change another project's tools | Detail › Projects checklist, or a cell in Compare projects |
| Sidebar **Tool library** (`navigation.lua:17`) | Open Settings › Tool library | Removed from the sidebar. Still in ⌘, › Tool library, the palette, the View menu and **⚙ Library** in the project view |
| Project **Tools** tab (`work.lua:28`, `root.lua:96`) | Project tools | The same tab shows the project view (c) |
| Library header **New…** (`tools.lua:524`) | New skill or profile | **New ▾** (Global) / **New in Harbor ▾** (project) |
| **Workspace / Library** chips, **Add from library… / Enabled only** (`:526-528`) | Switch scope, show everything | The entry point sets the scope. **Show [All / On here]** + **Add from library…** |
| **Compare workspaces** (`:529`) | Side-by-side matrix | **Compare projects** |
| Search, kind chips, **Filters** (Available, Project only, Global, Overrides, Disabled, Needs review) (`:156, 348-361`) | Find | Search, kind tabs, **Filter ▾** (§3b) |
| **On by default**, **Enable/Disable globally…** + confirm (`:83, 454-470`) | Library default | **Projects: All / Only the projects I choose**, with the same confirmation text |
| **Locked / Unlocked**, "Protect from Atlas edits" (`:84, 486-489`) | `skill_write locked` | **Protect from agent edits** switch |
| **On for new pi tabs** (`:70`) | `set_pi_extension` | Extension detail: **On for new pi tabs** (the library default) |
| **Managed by Claude Code** (`:63`) | Information | MCP row text + **Open settings file** (Mac) |
| Project **Inherit / On / Off** (`:418-425`) | `catalog_set_activation` | Project switch + ⋯ **Use library default** |
| **Trace** (`:465`) | Resolution steps | ⋯ **Why is it on?** |
| **Edit here → / Edit skill & sharing / Edit prompt & sharing** (`:457`) | Open the editor | **Edit** |
| **Reset to default…**, **Save model** (`:459, 493`) | Crew | More ▾ **Reset to default…**, **Change model…** |
| **Undo** (`tools.lua:522`, `instructions.lua:53`) | `ledger_undo` | Header **Undo** (both views); preview **Undo last apply** |
| Skills: **New skill…**, **Edit skill & sharing**, **Enabled** toggle (`settings_skills.lua:72-75, 147`) | Create, edit, archive/unarchive/activate | New ▾ › Skill…, **Edit**, More ▾ **Archive… / Restore / Activate** |
| Skills: **Trust assets**, **Verify**, **Run checks**, **Remove…**, **Purge…** (`:77-82, 89-95`) | Maintenance | More ▾, the same verbs; Verify keeps its "not a sandbox" warning |
| Skills: **Adopt…**, rename on conflict, project scope, archive (`:4-41, 84`) | Copy a harness's skill | Filter "Found in harness files" › item › **Copy into Deckhand…** (same flow) |
| Skills: **Preview adopting all skills…**, **Sync updated files…**, removed **Restore** / **Delete permanently…** (`:131-170`) | Bulk and backups | List ⋯ menu: **Copy all found skills…**, **Trust changed files…**. Filter "Archived or removed" |
| Crew: **Profiles / Native** tabs, **New profile…** (template, Save to), **Change model…**, **Edit prompt & sharing**, **Clone…**, **Archive… / Unarchive**, **Purge…**, **Adopt…**, **Adopt all native profiles…** (`settings_crew.lua:70, 133-145, 186-197`) | Crew management | Kind **Crew**. Filter "Found in harness files". New ▾ › Crew profile… (template + Save to). More ▾ for the rest |
| Settings › Harnesses › **Skills** and **Crew & Subagents** subpages (`settings.lua:23-24`) | The same lists | Folded into Tool library. `set_focus settings_crew` opens Tool library › Crew |
| Settings "Manage skills, extensions and agents →" (`settings.lua:897`) | Link | Kept, pointing to Tool library |
| Instructions: **Edit**, **Create & edit**, **Open file** (web), harness pills, **Inherit/Append/Replace**, **Preview**, **Adopt into shared/harness…** + Append/Replace + Archive + Confirm, **Apply to every harness**, other harnesses' plan cards (`instructions.lua:60-75, 143-171, 199-235`) | Instructions | §3a: Edit/Create per layer, a mode per harness row, the preview menu, "Copy into…", More ▾ **Write the plan for every harness**. The other plans come from the preview menu |
| Project settings: Instructions rows, the mode buttons, tool count rows → Project tools (`project_settings.lua:86-113`) | Links and counts | **Instructions & tools** section = the project view |
| Settings › Harnesses › Compare defaults mode buttons (`project_settings.lua` matrix) | `instructions_set` mode | Kept, relabelled (§3f) |
| Inspector "N tools enabled" (`inspector.lua:372`) | Opens Tools | Unchanged |
| Setup templates (`templates.lua`), Safety › Mods page (`settings.lua:278-316`), Agent access | Templates, mod safety, grants | Unchanged. Project rows show "From setup ‹name›" |

### (e) Web and phone

- **Authority doesn't change (F3).** On the web every control that changes something stays
  visible, **disabled**, and says **"At your Mac · ‹host›"** once per section (not on every row).
  This covers the Projects checklist, Harnesses chips, switches, New, Edit, More, the mode controls
  and Copy into…. **Preview**, **Why is it on?**, Compare projects and the project's own
  `AGENTS.md`/`CLAUDE.md` **Open file** (through Files, `ui_view.odin:2439-2459`) still work.
  Paths are withheld as they are today.
- **Phone (compact).** The Global view shows a kind menu, then the list, then the detail
  (pushed, with **‹ Tool library**). **Where it applies** opens a sheet. The project view is a
  single scrolling list with grouped sections, and the switch row is 44 pt high. Compare projects
  becomes a per-item list ("On in 11 of 12 projects"), never a wide table. Instructions show the
  layers stacked, with the harness menu above the preview.

### (f) Plain-language copy

| Today | Proposed label | Help text where needed |
|---|---|---|
| Inherit / Append / Replace (harness) | **Nothing extra / Add to shared / Replace shared** | "pi gets the shared file as is." / "…then pi.md." / "pi.md instead of the shared file." |
| Harness addition | **‹Harness› only** (`pi.md`) | |
| Shared / Project | **Shared** (Library) / **This project** | |
| `native_unmanaged`, "Native file (unmanaged)" | **Read by ‹harness› itself** | "Deckhand doesn't send or change this file." |
| managed / native / excluded | **Sent by Deckhand / Read by ‹harness› itself / Not sent** + reason | "Not sent: same text as AGENTS.md" |
| fresh / stale / none | **Up to date / Changed since written / Not written yet** | |
| Apply to every harness | **Write the plan for every harness** (More ▾) | Pending F2 |
| Adopt… / Adopt into… / Native · N | **Copy into Deckhand… / Copy into ‹file›… / Found in harness files (N)** | "The original stays unless you archive it." |
| Inherit / On / Off (tool) | **Use library default / On here / Off here** | |
| On by default · Enable/Disable globally | **All projects / Only the projects I choose** | |
| Sources: global, workspace, template, lock, restricted, external, missing, unsupported | **Library default · Set for this project · From setup ‹name› · Protected in library · Not allowed here: ‹reason› · Managed by ‹harness› · Missing · ‹Harness› can't use ‹kind›** | |
| Runtime: confirmed_loaded, pending_reload, restart_required, configured, unknown | **Loaded · Reload to use · Restart to use · Not running here · Not checked** | |
| Defined in Global/Project, Host: All agents | **Saved in: Library / This project** · **Harnesses: All** | |
| Sharing (editor tab) | **Limit** | "Written in the file; travels with it. Projects below can't turn it on." |
| Locked / Protect from Atlas edits | **Protect from agent edits** / **Protected** | |
| Shadows Deckhand / Shadowed in pi | **pi uses its own copy with this name** | |
| Trust assets / Sync updated files | **Trust changed files…** | |

## 4. Build plan

**Phases.** A and B land in the core first. C is the UI cut-over. D is docs, and goes with C.

| Phase | Files | Change |
|---|---|---|
| A · core, grow-only (S–M) | `src/core/tool_catalog.odin`, `command_table.odin`, `command_schema.odin`, `catalog_sources.odin`, new `prompt` writer (in `customization.odin` or a new file) | G2 `catalog_set_activations`, G3 Crew ids, G4 prompt source + `prompt_create`. `catalog_check()` invariant beside the store (no `on` entry equal to the default, no workspace entry for a locked def, ids unique), run from tests |
| B · core, delivery (M–L) | `skills.odin` (export), `subagent_export.odin`, `pi_integration.odin` (`-e`), the Claude, Codex, agy and Copilot start paths, `tool_catalog.odin:223` | G1: filter by `catalog_resolve` at tab start, and call `catalog_note_applied`. A limit or lock still wins first. No wire change |
| C · UI (L) | New `ui/deckhand/components/agent_setup.lua` (from `tools.lua`, which is removed), `instructions.lua`, `project_settings.lua`, `settings.lua` (rail, `COMPONENT`, subpage aliases), `navigation.lua`, `root.lua`, `palette.lua`, `location.lua`. `settings_skills.lua`/`settings_crew.lua` shrink to the adopt/bulk flows used from More ▾. `tool_editor.lua` (Sharing → Limit) | §3 |
| D · docs | `docs/GUIDE.md` (l. 59, 79, 2555-2640, 2705-2740, 3306-3320, 3558-3565), `docs/PROTOCOL.md` (2 commands), `PARITY-ACTIONS.md`, `PLATFORM-EXCEPTIONS.md` P2 row | The GUIDE unit test checks that every action is documented |

**API and IR.** Grow-only: two commands, new catalog ids and one view field, a per-item
`assign` summary (`{all, on, of}`) in `tools.catalog.items` so rows don't recount. No new UI
IR kinds: everything uses `ui.kit`. `schema/released-v1.json` gains commands only. No change to
`src/holder*` or `src/trust` (no `HOLDER_REV` bump).

**Tests** (AGENTS.md rules 1–9)

- **Core:** a `catalog_set_activations` round trip, with undo restoring the bytes and a refusal
  leaving state unchanged. An exhaustive check of 2 tools × 2 projects × {inherit, on, off} to
  depth 3, compared against a reference twin, with `catalog_check()` after each step. G1: a
  toggle-off identity per harness exporter (Off then Inherit gives the same export bytes), and a
  project Off removes exactly that item (a subset law). Update `tests/authority/matrix.golden`,
  `tests/command-codec/golden.txt` and the API schema tests.
- **uilua** (new `src/uilua/agent_setup_test.odin`; update `w10_control_plane_test`,
  `waveb_settings_test`, `waveb_work_test`, `w15_modes_polish_test`):
  1. **Nothing lost:** every (command, label) pair from §3d's left column can be reached in the new
     tree.
  2. **A web sweep:** every node that dispatches a mutating command is disabled, with "At your
     Mac · host" in its section.
  3. **The two entry points agree:** a project's switch state equals that project's row in the
     global checklist.
  4. **A copy lint:** the rendered text never contains `native_unmanaged`, `excluded`, `fresh`,
     `stale` or a bare `Inherit`.
- **Web:** `web/tests/uitree.test.ts`, the compact flow list → detail → sheet → back, with focus
  returning.
- **Scenes:** `tests/scripts/settings.txt` and the navigation scenes for the removed links.
  Run `./build.sh test`, `./build.sh scenes --changed` and `cd web && npm run check`.

**Size estimate.**

| Phase | Lines changed (incl. tests) | Time |
|---|---|---|
| A | ~350 | 1 day |
| B | ~500–700 | 2–3 days |
| C | ~1,400 (net ≈ −300 after merging three pages) | 3–4 days |
| D | ~200 | 0.5 day |

Overall **L**, about 2 worker lanes (core A+B, UI C+D).

**Risks**

- **R1:** G1 starts honouring project Off entries that today do nothing, and setup templates
  and Dry Dock recipes become real. Mitigation: before cut-over, a one-time **"These projects
  turn items off"** notice listing them, with **Undo**.
- **R2 (F2):** "Write the plan" may have no reader. Check the delivery path before the copy
  promises anything. If nothing reads it, keep it under More ▾ as "Write plan files".
- **R3:** The file **Limit** and the **Projects** assignment both exist. The copy has to keep
  them apart (Q4).
- **R4:** Compare projects cost: keep the 40-row paging (`tools.lua:164`) and resolve only the
  page shown.
- **R5:** The Settings dialog width (1120) holds the list, the detail and the checklist. The
  compact layout is the fallback below "wide".

## 5. Open questions (with recommendations)

1. **Should "On/Off for this project" really change what agents get (G1)?** Today it doesn't.
   *Recommend: yes. Land G1 before the UI. Otherwise the new switches promise something they
   don't do.*
2. **Where does a skill made "in this project" live?** In the library, limited to the project
   (works today), or in the repo (`.deckhand/skills/`, shared through git, like Crew's
   `.deckhand/agents/`)? *Recommend: the library for now (no core change), with the copy saying
   "Saved in your library, used only in Harbor". Revisit repo-stored skills as their own change.*
3. **MCP servers:** read-only rows from Claude Code and Codex, or Deckhand-managed servers you can
   create and assign? *Recommend: read-only with **Open settings file** now. A Deckhand MCP
   registry, sent per run via `--mcp-config` / `-c mcp_servers.*`, as a separate lane.*
4. **The `projects:` limit already written in skill and Crew files:** convert it into Projects
   assignments, or keep it as a separate **Limit**? *Recommend: keep it as **Limit**, shown in the
   detail and the editor. Don't migrate it: it travels with the file and a limit is a ceiling,
   not a switch.*
5. **Navigation:** remove both sidebar links and keep the project **Tools** tab as the project
   view? *Recommend: yes. Remove **All workspace tools** and **Tool library** from the sidebar,
   keep the Tools tab, and mount the same view in Project settings › Instructions & tools.*
