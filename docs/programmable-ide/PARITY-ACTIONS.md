# Parity audit A: actions, menus, palette, shortcuts and settings

This is a read-only audit of feature parity between the native UI in v0.25.0 and the Lua UI on
`feat/ux-parity-actions`. Nothing was built or launched. Every finding comes from reading the
source.

- **Legacy baseline:** `v0.25.0` = `origin/main` = `643a9c1d` (W00). The local `main` ref in this
  clone is stale: it points to `7482d1eb`, which is older than v0.25.0. Only 246 action rows were
  found there, so it was not used. Every legacy citation reads `git show 643a9c1d:<path>`.
- **New UI:** HEAD `09a2fe79`. The audit read:
  - `src/actions.odin` (the native action table, still the source for the menu bar, shortcuts and
    the Mac palette)
  - `src/menubar.odin`
  - `src/ui_host_bridge.odin`
  - `src/core/ui_view.odin`
  - `ui/deckhand/**`

**After the audit — forms and triage:** The historical counts below describe `09a2fe79`.
The Mac palette now opens the structured Job sheet, targets the first open question (not a
queued reply), and exposes Approve, Dismiss and Not now for the reviewed Inbox card. Setup
has Main, Chats, Accounts and Layout again. See [the guide](../GUIDE.md#the-job-sheet) for
current controls and paired-browser limits.

**Changes › Open** now opens the selected hunk in the editor on Mac, web and phone,
including in verified sibling worktrees listed by Git for the project. Editing and saving
the document does not switch the Files tree.

## Status key

| Status | Meaning |
|---|---|
| **OK** | A visible control reaches it with the same outcome: a menu item, its shortcut, a palette row, or a button or menu in a Lua component. |
| **PARTIAL** | It can be reached, but something it had is missing. The note says what. |
| **MISSING** | Nothing reaches it. |
| **BROKEN** | It can be reached, but it does nothing visible or the wrong thing. |
| **N/A-retired** | Retired by W00 §2. No item in scope fell in this class; see the Skills row in §5. |
| **UNVERIFIED** | It can't be decided statically. The note gives the reason. |

## How reachability works on this branch (read this first)

- **Menu bar.** `src/menubar.odin` still installs the AppKit menu bar from `MENUBAR`. All **114**
  legacy leaf items are present, in the same menus. Four items were added: Edit UI…, New Dry
  Dock…, Fleet and Look › Study 06.
  - Every action that has a shortcut is in the menu bar, in both versions.
  - Shortcuts reach actions through `menubar_key_action` and the hard-coded keys in
    `src/main.odin:906-940`, unchanged from v0.25.0.
  - ⌘L in a browser tab moved from `main.odin` to `browser_polish.odin:1346`.
- **Palette on the Mac (⌘K).** While the palette has the focus, `deck.view.actions` is every
  `ACTIONS` row except the `no_palette` ones (`src/ui_host_bridge.odin:682-710`). The palette shows
  them as rows (`ui/deckhand/components/palette.lua:111-114`), greyed when `make` fails, and runs
  them as a native click (`ui_host_bridge.odin:1322`).
  - So every surviving palette action can be reached on the Mac. A palette action is "OK" below
    unless what it *does* no longer shows in the Lua UI.
- **Palette on web and phone.** It is never live (`ui_host_bridge.odin:432-434`). It offers only the
  quick rows and the `DESK` rows (`palette.lua:10-24`, `:59-80`, `:115-117`).
  - v0.25.0 had no web palette, menu bar or action table (W00 §3.1: palette and Settings were web
    GAPs).
  - So the web/phone column is filled in only where v0.25.0's Preact client offered the same
    outcome. Examples: the sidebar chips, sort and row menus (`web/src/app/Sidebar.tsx` @643a9c1d),
    the bell, the Deck, Atlas, text size and the tab strip. Everything else is "—".
- **Settings dialog** (`ui/deckhand/components/settings.lua`). It renders every one of the 77
  registry rows from `deck.view.settings.items` (`src/core/ui_view.odin:1305-1357`). The registry
  is unchanged except that the `look` row gained Study 06 (`git diff 643a9c1d -- src/core/settings_registry.odin`).
  - An action that only sets the focus to `"settings"` opens the dialog on the **last-used section**.
    By default that is "instructions" (`settings.lua:760`, `:802`).
  - Only five focus names jump to a section: `shortcuts`, `settings_tools`, `settings_crew`,
    `settings_mods` and `settings_instructions` (`settings.lua:820`).

## Summary counts

| Area | Items | OK | PARTIAL | MISSING | BROKEN | Other |
|---|---|---|---|---|---|---|
| `ACTIONS` ids in v0.25.0, Mac | 250 | 213 | 28 | 3 | 6 | — |
| … of which still in `src/actions.odin` | 233 | 206 | 21 | 0 | 6 | — |
| … of which removed from `src/actions.odin` (capability judged) | 17 | 7 | 7 | 3 | 0 | — |
| `ACTIONS` ids, web/phone where v0.25.0's web had the outcome | 48 | 41 | 5 | 1 | 0 | 1 n/a (`User_Here`) |
| Menu leaf items (v0.25.0) | 114 | 104 | 10 | 0 | 0 | — |
| Extra shortcuts (`SHORTCUTS_EXTRA`) | 14 | 0 | 14 | 0 | 0 | — |
| Settings registry rows | 77 | 76 | 1 | 0 | 0 | — |
| Bespoke settings pages | 8 | 3 | 5 | 0 | 0 | — |
| Palette capabilities | 7 | 2 | 4 | 0 | 0 | 1 n/a (web) |

What the counts show:

- **Menu items.** All 114 survive, with the same ids, titles and shortcuts. Their 10 PARTIALs come
  from the actions behind them: `machine_add`, `open_file`, `filter`, `session_1` … `session_6`
  and `shortcuts`.
- **Retired items.** No N/A-retired class applies to an action, menu item or setting. The only
  retirement touched is the Skills page's "Allow Atlas patches" (#621).
- **The 17 removed action ids** are:
  - `new_session_elsewhere`, `continue_elsewhere`
  - `investigate_problem`, `atlas_applied_to_tab`
  - `atlas_inbox_approve`, `atlas_inbox_dismiss`, `atlas_inbox_dismiss_once`
  - `setup_pick_main`, `setup_pick_account`, `setup_pick_chats`
  - `answer_action_item`
  - `machine_remove`, `machine_connect`, `machine_open_page`
  - `new_app_tab`
  - `files_new_file`, `files_new_folder`

  Each row in §1 judges the capability, not the id.
- **Actions added since v0.25.0:** `look_study06`, `show_fleet`, `edit_ui`, `new_dry_dock` and `show_tool_library`.

## 1. Actions (`ACTIONS`, 250 in v0.25.0)

How to read the columns:

- **Legacy location:** the v0.25.0 menu, its shortcut, whether it was a palette row, and the
  Settings row whose control ran it.
- **New location:** the same for HEAD, plus the action's `src/actions.odin` line and the Lua
  control that reaches the same outcome, where there is one.
- **"palette"** means the Mac palette's live action list (`ui_host_bridge.odin:682-710`,
  `palette.lua:111-114`).

| Action id | Legacy location (v0.25.0) | New location (file:line) | Mac | Web/phone | Gap / fix note |
|---|---|---|---|---|---|
| `palette` | Menu View; ⌘K | Menu View (`menubar.odin:122`); ⌘K · `actions.odin:113` | OK | — |  |
| `confirm_pending` | palette | palette · `actions.odin:114`; protected native approval in the root (`root.lua:84-95`) | OK | OK |  |
| `cancel_pending` | palette | palette · `actions.odin:126`; protected native approval in the root (`root.lua:84-95`) | OK | OK |  |
| `new_chat` | Menu File; ⌘N; palette | Menu File (`menubar.odin:69`); ⌘N; palette · `actions.odin:140`; Bridge "New…" → `deckhand.picker` (`bridge.lua:81`, `root.lua:8`) | OK | OK |  |
| `new_session` | Menu File; ⇧⌘N; palette | Menu File (`menubar.odin:70`); ⇧⌘N; palette · `actions.odin:145`; Bridge "New…" → `deckhand.picker` (`bridge.lua:81`, `root.lua:8`) | OK | OK |  |
| `new_session_elsewhere` | palette | id removed from `src/actions.odin`; picker lists other machines' projects (`picker.lua:353-364`); machine menu "Add folder on …" (`sidebar.lua:271`) | PARTIAL | — | No explicit "New session on another machine…" entry; it works only by choosing a remote project in the picker. |
| `continue_elsewhere` | palette | id removed from `src/actions.odin`; pi tab tools "Continue elsewhere…" (`work.lua:131-133`, `:154-163`; `pi_handoff`) | OK | — | Adapted: no palette row; only on the focused pi tab. |
| `claude_skip_permissions` | palette; Settings › Harnesses & Accounts (`claude_skip_permissions`) | palette; Settings › Harnesses · `actions.odin:159` | OK | — |  |
| `claude_usage_statusline` | palette; Settings › Harnesses & Accounts (`claude_usage_statusline`) | palette; Settings › Harnesses · `actions.odin:163` | OK | — |  |
| `claude_usage_background` | palette; Settings › Harnesses & Accounts (`claude_usage_background`) | palette; Settings › Harnesses · `actions.odin:166` | OK | — |  |
| `claude_default_flags` | palette; Settings › Harnesses & Accounts (`claude_default_flags`) | palette; Settings › Harnesses · `actions.odin:170`; field + Save in Settings › Harnesses (`settings.lua:454-456`) | PARTIAL | — | Opens Settings on the last-used section, not the flags field (`actions.odin:170-185`); legacy opened the field for editing (`settings_page_flags_edit`). |
| `codex_default_flags` | palette; Settings › Harnesses & Accounts (`codex_default_flags`) | palette; Settings › Harnesses · `actions.odin:173`; field + Save in Settings › Harnesses (`settings.lua:454-456`) | PARTIAL | — | Opens Settings on the last-used section, not the flags field (`actions.odin:170-185`); legacy opened the field for editing (`settings_page_flags_edit`). |
| `agy_default_flags` | palette; Settings › Harnesses & Accounts (`agy_default_flags`) | palette; Settings › Harnesses · `actions.odin:176`; field + Save in Settings › Harnesses (`settings.lua:454-456`) | PARTIAL | — | Opens Settings on the last-used section, not the flags field (`actions.odin:170-185`); legacy opened the field for editing (`settings_page_flags_edit`). |
| `copilot_default_flags` | palette; Settings › Harnesses & Accounts (`copilot_default_flags`) | palette; Settings › Harnesses · `actions.odin:179`; field + Save in Settings › Harnesses (`settings.lua:454-456`) | PARTIAL | — | Opens Settings on the last-used section, not the flags field (`actions.odin:170-185`); legacy opened the field for editing (`settings_page_flags_edit`). |
| `pi_default_flags` | palette; Settings › Harnesses & Accounts (`pi_default_flags`) | palette; Settings › Harnesses · `actions.odin:182`; field + Save in Settings › Harnesses (`settings.lua:454-456`) | PARTIAL | — | Opens Settings on the last-used section, not the flags field (`actions.odin:170-185`); legacy opened the field for editing (`settings_page_flags_edit`). |
| `codex_full_access` | palette; Settings › Harnesses & Accounts (`codex_full_access`) | palette; Settings › Harnesses · `actions.odin:185` | OK | — |  |
| `chats_dir` | palette; Settings › Sessions, Folders & Safety (`chats_dir`) | palette; Settings › Sessions & files · `actions.odin:188`; Settings › Sessions & files folders (`settings.lua:509-518`, `:553-566`) | OK | — |  |
| `chats_dir_default` | palette; Settings › Sessions, Folders & Safety (`chats_dir`) | palette; Settings › Sessions & files · `actions.odin:195`; Settings › Sessions & files folders (`settings.lua:509-518`, `:553-566`) | OK | — |  |
| `chat_instructions` | palette | palette · `actions.odin:204` | OK | — |  |
| `new_shell_tab` | Menu File; ⌘T; palette | Menu File (`menubar.odin:71`); ⌘T; palette · `actions.odin:214`; tab strip New menu (`work.lua:324-342`, `:364-368`, `:536-546`) | OK | OK |  |
| `new_claude_tab` | Menu File; ⌥⌘T; palette | Menu File (`menubar.odin:72`); ⌥⌘T; palette · `actions.odin:220`; tab strip New menu (`work.lua:324-342`, `:364-368`, `:536-546`) | OK | OK |  |
| `new_codex_tab` | palette | palette · `actions.odin:227`; tab strip New menu (`work.lua:324-342`, `:364-368`, `:536-546`) | OK | — |  |
| `new_agy_tab` | palette | palette · `actions.odin:234`; tab strip New menu (`work.lua:324-342`, `:364-368`, `:536-546`) | OK | — |  |
| `new_copilot_tab` | palette | palette · `actions.odin:240`; tab strip New menu (`work.lua:324-342`, `:364-368`, `:536-546`) | OK | — |  |
| `new_claude_tab_flags` | palette | palette · `actions.odin:250`; picker flags field (`picker.lua:112`, `:131-166`); project menu "New session with flags…" (`picker.lua:258`) | OK | — |  |
| `new_codex_tab_flags` | palette | palette · `actions.odin:253`; picker flags field (`picker.lua:112`, `:131-166`); project menu "New session with flags…" (`picker.lua:258`) | OK | — |  |
| `new_agy_tab_flags` | palette | palette · `actions.odin:256`; picker flags field (`picker.lua:112`, `:131-166`); project menu "New session with flags…" (`picker.lua:258`) | OK | — |  |
| `new_copilot_tab_flags` | palette | palette · `actions.odin:259`; picker flags field (`picker.lua:112`, `:131-166`); project menu "New session with flags…" (`picker.lua:258`) | OK | — |  |
| `new_session_flags` | palette | palette · `actions.odin:247`; picker flags field (`picker.lua:112`, `:131-166`); project menu "New session with flags…" (`picker.lua:258`) | OK | — |  |
| `claude_held_send` | palette | palette · `actions.odin:262`; held-texts bar Send now / Drop (`work.lua:243-244`) | OK | OK |  |
| `claude_held_drop` | palette | palette · `actions.odin:268`; held-texts bar Send now / Drop (`work.lua:243-244`) | OK | OK |  |
| `new_browser_tab` | Menu File; palette | Menu File (`menubar.odin:73`); palette · `actions.odin:275`; tab strip New menu (`work.lua:324-342`, `:364-368`, `:536-546`) | OK | — |  |
| `browser_back` | palette | palette · `actions.odin:280`; native browser bar and its menus (`browser_polish.odin:586-615`, `browser_nav.odin`) | OK | — | Platform-only (CEF), as before. |
| `browser_forward` | palette | palette · `actions.odin:285`; native browser bar and its menus (`browser_polish.odin:586-615`, `browser_nav.odin`) | OK | — | Platform-only (CEF), as before. |
| `browser_reload` | palette | palette · `actions.odin:290`; native browser bar and its menus (`browser_polish.odin:586-615`, `browser_nav.odin`) | OK | — | Platform-only (CEF), as before. |
| `browser_find` | Menu Edit; palette | Menu Edit (`menubar.odin:100`); palette · `actions.odin:297`; native browser bar and its menus (`browser_polish.odin:586-615`, `browser_nav.odin`) | OK | — | Platform-only (CEF), as before. |
| `browser_zoom_in` | Menu View; palette | Menu View (`menubar.odin:145`); palette · `actions.odin:302`; native browser bar and its menus (`browser_polish.odin:586-615`, `browser_nav.odin`) | OK | — | Platform-only (CEF), as before. |
| `browser_zoom_out` | Menu View; palette | Menu View (`menubar.odin:146`); palette · `actions.odin:303`; native browser bar and its menus (`browser_polish.odin:586-615`, `browser_nav.odin`) | OK | — | Platform-only (CEF), as before. |
| `browser_zoom_reset` | Menu View; palette | Menu View (`menubar.odin:147`); palette · `actions.odin:304`; native browser bar and its menus (`browser_polish.odin:586-615`, `browser_nav.odin`) | OK | — | Platform-only (CEF), as before. |
| `browser_devtools` | Menu View; palette | Menu View (`menubar.odin:148`); palette · `actions.odin:305`; native browser bar and its menus (`browser_polish.odin:586-615`, `browser_nav.odin`) | OK | — | Platform-only (CEF), as before. |
| `browser_agent_takeover` | palette | palette · `actions.odin:312`; native agent strip (`browser_agent.odin:1302-1303`) | OK | — |  |
| `browser_agent_handback` | palette | palette · `actions.odin:317`; native agent strip (`browser_agent.odin:1302-1303`) | OK | — |  |
| `browser_agent_stop` | palette | palette · `actions.odin:322`; native agent strip (`browser_agent.odin:1302-1303`) | OK | — |  |
| `browser_external` | palette | palette · `actions.odin:327`; native browser bar and its menus (`browser_polish.odin:586-615`, `browser_nav.odin`) | OK | — | Platform-only (CEF), as before. |
| `browser_open_popup` | palette | palette · `actions.odin:332`; native browser bar and its menus (`browser_polish.odin:586-615`, `browser_nav.odin`) | OK | — | Platform-only (CEF), as before. |
| `browser_downloads` | palette | palette · `actions.odin:337`; native browser bar and its menus (`browser_polish.odin:586-615`, `browser_nav.odin`) | OK | — | Platform-only (CEF), as before. |
| `close_tab` | Menu File; ⌘W; palette | Menu File (`menubar.odin:79`); ⌘W; palette · `actions.odin:341`; tab × and tab menu Close (`work.lua:311-312`, `:96`) | OK | OK |  |
| `changes_open` | Menu View; palette | Menu View (`menubar.odin:119`); palette · `actions.odin:353`; New tab › Changes (`work.lua:325-327`, `:544`), IDE Changes (`ide.lua:416`) | OK | — |  |
| `restart_session` | Menu File; palette | Menu File (`menubar.odin:80`); palette · `actions.odin:365`; Bridge row menu (`sidebar.lua:335`, `:340`), Deck × (`deck.lua:21`) | OK | — |  |
| `close_session` | Menu File; palette | Menu File (`menubar.odin:81`); palette · `actions.odin:370`; Bridge row menu (`sidebar.lua:335`, `:340`), Deck × (`deck.lua:21`) | OK | OK |  |
| `reopen_closed_tab` | Menu File; ⇧⌘T; palette | Menu File (`menubar.odin:82`); ⇧⌘T; palette · `actions.odin:376` | OK | — |  |
| `ask_agent` | palette | palette · `actions.odin:377`; Bridge Atlas button (`bridge.lua:83-85`) | OK | OK | The ⌘J drawer became the Atlas page (`root.lua:188`). |
| `agent_model` | palette; Settings › Atlas & Learning (`atlas_model`) | palette; Settings › Atlas · `actions.odin:382`; Inspector Atlas "Model" (`inspector.lua:367-368`), Settings › Atlas model list (`settings.lua:382-406`) | OK | — |  |
| `agent_model_pop` | Settings › Atlas & Learning (`atlas_model`) | Settings › Atlas · `actions.odin:386`; Inspector Atlas "Model" (`inspector.lua:367-368`) | OK | — | no_palette, as before. |
| `review_model` | palette; Settings › Atlas & Learning (`review_model`) | palette; Settings › Atlas › Identity, models & memory · `actions.odin:391`; editor at Settings › Atlas › Identity, models & memory (`settings.lua:382-406`) | PARTIAL | — | The action only sets focus "settings" (`actions.odin:390-404`): Settings opens on the last-used section (default "instructions", `settings.lua:760`, `:802`, `:820`), not on this row. Legacy opened the row's inline editor (`settings_page_review_model_edit`). |
| `investigator_model` | palette; Settings › Atlas & Learning (`investigator_model`) | palette; Settings › Atlas › Identity, models & memory · `actions.odin:398`; editor at Settings › Atlas › Identity, models & memory (`settings.lua:382-406`) | PARTIAL | — | The action only sets focus "settings" (`actions.odin:390-404`): Settings opens on the last-used section (default "instructions", `settings.lua:760`, `:802`, `:820`), not on this row. Legacy opened the row's inline editor (`settings_page_review_model_edit`). |
| `memory_cross_project` | palette; Settings › Atlas & Learning (`memory_cross_project`) | palette; Settings › Atlas › Identity, models & memory · `actions.odin:405` | OK | — |  |
| `investigate_problem` | palette | id removed from `src/actions.odin`; Atlas › Insights case Investigate (`atlas.lua:199-200`) | PARTIAL | — | The palette problem list (any context) is gone; investigate from the Atlas page only. |
| `agent_prompt` | palette | palette · `actions.odin:409`; Settings › Atlas "Edit prompt" (`settings.lua:701`, `:831-834`) | OK | — |  |
| `atlas_tab_chat` | palette | palette · `actions.odin:416`; Bridge Atlas button (`bridge.lua:83-85`) | OK | OK | The ⌘J drawer became the Atlas page (`root.lua:188`). |
| `atlas_tab_inbox` | palette | palette · `actions.odin:420`; Atlas page section tabs (`atlas.lua:10-16`, `:456-460`) | OK | OK |  |
| `atlas_tab_memory` | palette | palette · `actions.odin:424`; Atlas page section tabs (`atlas.lua:10-16`, `:456-460`) | OK | OK |  |
| `atlas_tab_insights` | palette | palette · `actions.odin:428`; Atlas page section tabs (`atlas.lua:10-16`, `:456-460`) | OK | OK |  |
| `atlas_tab_history_safety` | palette | palette · `actions.odin:432`; Atlas page section tabs (`atlas.lua:10-16`, `:456-460`) | OK | OK |  |
| `atlas_tab_skills_rules` | palette | palette · `actions.odin:436`; Settings › Tool library › Crew (`settings_crew`) | OK | — |  |
| `atlas_tab_mods` | palette | palette · `actions.odin:440`; Settings › Safety › Mods (`settings.lua:820`) | OK | — |  |
| `atlas_tab_jobs` | palette | palette · `actions.odin:444`; navigator All jobs (`navigation.lua:18`), Work mode Jobs (`work.lua:26`) | OK | — |  |
| `atlas_applied_to_tab` | palette | id removed from `src/actions.odin`; nearest: Inspector Context active tools (`inspector.lua:336-347`), Instructions effective layers (`instructions.lua:194-197`) | MISSING | — | No per-tab "what Atlas applied here" view or command. |
| `atlas_inbox_approve` | palette | id removed from `src/actions.odin`; Inbox card Approve (`atlas.lua:84`) | PARTIAL | — | Card buttons only; the A/D/X keyboard triage and palette rows are gone (the Lua API has no letter shortcuts, `ui/api.lua` `shortcut`). |
| `atlas_inbox_dismiss` | palette | id removed from `src/actions.odin`; Inbox card Dismiss (`atlas.lua:85`) | PARTIAL | — | As above. |
| `atlas_inbox_dismiss_once` | palette | id removed from `src/actions.odin`; Inbox card Defer (`atlas.lua:86`) | PARTIAL | — | As above ("Not now" is now "Defer"). |
| `show_jobs` | Menu View; palette; Settings › Automation & Jobs (`jobs`) | Menu View (`menubar.odin:117`); palette; Settings › Job defaults · `actions.odin:449`; navigator All jobs (`navigation.lua:18`), Work mode Jobs (`work.lua:26`) | OK | — |  |
| `job_new` | palette | palette · `actions.odin:452`; Jobs mode with `deckhand.job_sheet` (`jobs.lua:278`) | PARTIAL | — | Only switches to the Jobs tab (`actions.odin:461-464`); legacy opened the job sheet. The Lua sheet writes a note and says to edit it for model, cost, timeout, turns, hours, script and handoff (`job_sheet.lua:55`): no schedule/owner/run-dir/limits form. |
| `setup` | Menu Deckhand; palette; Settings › General & Appearance (`setup`) | Menu Deckhand (`menubar.odin:58`); palette; Settings › Appearance · `actions.odin:457`; Settings › Appearance "Set up…" (`settings.lua:509`), Harnesses "Setup checklist…" (`settings.lua:693`) | OK | — | The Lua setup sheet is reduced (see removed `setup_pick_*`). |
| `home_dir` | palette; Settings › Sessions, Folders & Safety (`main_folder`) | palette; Settings › Sessions & files · `actions.odin:460`; Settings › Sessions & files folders (`settings.lua:509-518`, `:553-566`) | OK | — |  |
| `folder_change` | Settings › Sessions, Folders & Safety (`subfolders`) | Settings › Sessions & files · `actions.odin:465`; Settings › Sessions & files › Subfolders Change… (`settings.lua:562-564`, `ui_host_bridge.odin:1222-1233`) | OK | — | no_palette, as before. |
| `claude_account_add` | palette; Settings › Harnesses & Accounts (`claude_accounts`) | palette; Settings › Harnesses · `actions.odin:470`; Settings › Harnesses accounts: typed folder + Add account (`settings.lua:321-366`) | OK | — | Settings uses a typed path; the native folder picker is palette-only. |
| `codex_account_add` | palette; Settings › Harnesses & Accounts (`codex_accounts`) | palette; Settings › Harnesses · `actions.odin:475`; Settings › Harnesses accounts: typed folder + Add account (`settings.lua:321-366`) | OK | — | Settings uses a typed path; the native folder picker is palette-only. |
| `agy_account_add` | palette; Settings › Harnesses & Accounts (`agy_accounts`) | palette; Settings › Harnesses · `actions.odin:480`; Settings › Harnesses accounts: typed folder + Add account (`settings.lua:321-366`) | OK | — | Settings uses a typed path; the native folder picker is palette-only. |
| `setup_pick_main` | — | id removed from `src/actions.odin`; setup main-folder field and candidate list (`setup.lua:108-116`) | PARTIAL | — | No native folder picker in Set up Deckhand; typed path or a found candidate only. |
| `setup_pick_account` | — | id removed from `src/actions.odin`; moved: Settings › Harnesses accounts (`settings.lua:321-375`) | MISSING | — | The setup sheet no longer has the accounts step. |
| `setup_pick_chats` | — | id removed from `src/actions.odin`; moved: Settings › Sessions & files Chats folder (`settings.lua:428`, `:519`) | MISSING | — | The setup sheet no longer has the chats-folder step. |
| `jobs_pause_all` | palette | palette · `actions.odin:484`; Jobs kill switch (`jobs.lua:92-93`), Settings › Job defaults switch | OK | — |  |
| `jobs_resume_all` | palette | palette · `actions.odin:488`; Jobs kill switch (`jobs.lua:92-93`), Settings › Job defaults switch | OK | — |  |
| `jobs_stop_all` | palette | palette · `actions.odin:492`; per-job Stop (`jobs.lua:174`) | OK | — |  |
| `toggle_agent` | Menu View; ⌘J; palette | Menu View (`menubar.odin:124`); ⌘J; palette · `actions.odin:496`; Bridge Atlas button (`bridge.lua:83-85`) | OK | OK | The ⌘J drawer became the Atlas page (`root.lua:188`). |
| `pin_agent` | palette | palette · `actions.odin:500`; no Lua reader | BROKEN | — | The agent drawer was deleted (W14); `Set_Layout{drawer_pinned}` (`actions.odin:500-502`) has no reader under `ui/`. Retire the action (and its GUIDE row) or map it to Atlas. |
| `agent_notify` | palette; Settings › Notifications (`agent_notify`) | palette; Settings › Notifications · `actions.odin:503` | OK | — |  |
| `notifications` | Menu View; palette | Menu View (`menubar.odin:123`); palette · `actions.odin:507`; Bridge bell (`bridge.lua:54`) | OK | OK |  |
| `notifications_read` | palette | palette · `actions.odin:510`; bell dialog Mark all read / Clear (`notifications.lua:42-43`) | OK | OK |  |
| `notifications_clear` | palette | palette · `actions.odin:514`; bell dialog Mark all read / Clear (`notifications.lua:42-43`) | OK | OK |  |
| `bell_finished` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:518` | OK | — |  |
| `bell_waiting` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:521` | OK | — |  |
| `bell_errors` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:524` | OK | — |  |
| `bell_jobs` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:527` | OK | — |  |
| `bell_os_waiting` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:531` | OK | — |  |
| `bell_os_finished` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:532` | OK | — |  |
| `bell_os_errors` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:533` | OK | — |  |
| `bell_os_jobs` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:534` | OK | — |  |
| `bell_sound_waiting` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:535` | OK | — |  |
| `bell_sound_finished` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:536` | OK | — |  |
| `bell_sound_errors` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:537` | OK | — |  |
| `bell_sound_jobs` | palette; Settings › Notifications (`notify_grid`) | palette; Settings › Notifications · `actions.odin:538` | OK | — |  |
| `bell_dock` | palette; Settings › Notifications (`bell_dock`) | palette; Settings › Notifications · `actions.odin:539` | OK | — |  |
| `toggle_left` | Menu View; ⌘B; palette | Menu View (`menubar.odin:111`); ⌘B; palette · `actions.odin:542`; Bridge hide (`bridge.lua:56`), status-bar Show Bridge (`root.lua:139`), Inspector toggle (`work.lua:396`) | OK | — |  |
| `toggle_right` | Menu View; ⌥⌘B; palette | Menu View (`menubar.odin:120`); ⌥⌘B; palette · `actions.odin:545`; Bridge hide (`bridge.lua:56`), status-bar Show Bridge (`root.lua:139`), Inspector toggle (`work.lua:396`) | OK | — |  |
| `answer_action_item` | palette | id removed from `src/actions.odin`; Inspector Action items (`inspector.lua:380`) + `deckhand.answer` (`answer.lua:22-113`) | PARTIAL | — | No palette row or keyboard route to the open question. |
| `settings` | Menu Deckhand; Menu View; ⌘,; palette | Menu Deckhand (`menubar.odin:57`); Menu View (`menubar.odin:115`); ⌘,; palette · `actions.odin:549`; navigator Settings (`navigation.lua:22`), Inspector gear (`inspector.lua:270`) | OK | — | Keyboard & Menus lists only menu items (`ui_host_bridge.odin:643-672`), not the 14 SHORTCUTS_EXTRA (see §4). |
| `quick_settings` | — |  · `actions.odin:552`; Inspector gear → Settings (`inspector.lua:270`) | PARTIAL | — | The gear quick-settings popover (W00 `deck.overlay.quick_settings`) has no Lua component; the action now opens the full Settings dialog. no_palette and not in a menu, as before. |
| `edit_pi_settings` | palette | palette · `actions.odin:555` | OK | — |  |
| `edit_pi_models` | palette | palette · `actions.odin:556` | OK | — |  |
| `edit_pi_agents_md` | palette | palette · `actions.odin:557` | OK | — |  |
| `edit_project_settings` | palette | palette · `actions.odin:558` | OK | — |  |
| `edit_claude_settings` | palette | palette · `actions.odin:560` | OK | — |  |
| `edit_claude_md` | palette | palette · `actions.odin:561` | OK | — |  |
| `edit_claude_project_settings` | palette | palette · `actions.odin:562` | OK | — |  |
| `shortcuts` | Menu Help; ⌘/; palette; Settings › General & Appearance (`shortcuts`) | Menu Help (`menubar.odin:202`); ⌘/; palette; Settings › Appearance › Keyboard & Menus · `actions.odin:563`; Settings › Appearance › Keyboard & Menus (`settings.lua:192-207`) | PARTIAL | — | The legacy shortcuts sheet also listed SHORTCUTS_EXTRA (`ui_toolbar.odin:703` @v0.25.0); the Lua page lists menu shortcuts only (`ui_host_bridge.odin:643-672`). |
| `look_graphite` | Menu View › Look; palette; Settings › General & Appearance (`look`) | Menu View › Look (`menubar.odin:134`); palette; Settings › Appearance · `actions.odin:567` | OK | — |  |
| `look_warm` | Menu View › Look; palette; Settings › General & Appearance (`look`) | Menu View › Look (`menubar.odin:135`); palette; Settings › Appearance · `actions.odin:568` | OK | — |  |
| `look_ghostty` | Menu View › Look; palette; Settings › General & Appearance (`look`) | Menu View › Look (`menubar.odin:136`); palette; Settings › Appearance · `actions.odin:569` | OK | — |  |
| `appearance_system` | Menu View › Appearance; palette; Settings › General & Appearance (`appearance`) | Menu View › Appearance (`menubar.odin:128`); palette; Settings › Appearance · `actions.odin:570` | OK | — |  |
| `appearance_light` | Menu View › Appearance; palette; Settings › General & Appearance (`appearance`) | Menu View › Appearance (`menubar.odin:129`); palette; Settings › Appearance · `actions.odin:571` | OK | — |  |
| `appearance_dark` | Menu View › Appearance; palette; Settings › General & Appearance (`appearance`) | Menu View › Appearance (`menubar.odin:130`); palette; Settings › Appearance · `actions.odin:572` | OK | — |  |
| `text_small` | palette; Settings › General & Appearance (`text_size`) | palette; Settings › Appearance · `actions.odin:573` | OK | — |  |
| `text_medium` | palette; Settings › General & Appearance (`text_size`) | palette; Settings › Appearance · `actions.odin:574` | OK | — |  |
| `text_default` | palette; Settings › General & Appearance (`text_size`) | palette; Settings › Appearance · `actions.odin:575` | OK | — |  |
| `text_large` | palette; Settings › General & Appearance (`text_size`) | palette; Settings › Appearance · `actions.odin:576` | OK | — |  |
| `reduce_motion` | Menu View; palette; Settings › General & Appearance (`reduce_motion`) | Menu View (`menubar.odin:138`); palette; Settings › Appearance · `actions.odin:577` | OK | — |  |
| `dim_panes` | Menu View; palette; Settings › General & Appearance (`dim_panes`) | Menu View (`menubar.odin:139`); palette; Settings › Appearance · `actions.odin:580` | OK | — |  |
| `rescan` | palette; Settings › Sessions, Folders & Safety (`rescan`) | palette; Settings › Sessions & files · `actions.odin:583`; Settings Rescan (`settings.lua:519`), accounts Scan again (`settings.lua:355-357`) | OK | — |  |
| `refresh_usage` | palette | palette · `actions.odin:585`; Bridge Usage → `deckhand.usage` Refresh (`usage.lua:112`); Inspector Usage "Details" (`inspector.lua:402`) | OK | — |  |
| `usage_page` | palette | palette · `actions.odin:589`; Bridge Usage → `deckhand.usage` Refresh (`usage.lua:112`); Inspector Usage "Details" (`inspector.lua:402`) | OK | — |  |
| `refresh_shell_env` | palette; Settings › Sessions, Folders & Safety (`refresh_shell_env`) | palette; Settings › Sessions & files · `actions.odin:591` | OK | — |  |
| `copy_control_token` | palette; Settings › General & Appearance (`control_token`) | palette; Settings › Safety · `actions.odin:594` | OK | — |  |
| `separate_core` | palette; Settings › Sessions, Folders & Safety (`separate_core`) | palette; Settings › Sessions & files · `actions.odin:595` | OK | — |  |
| `remote_machines` | palette; Settings › Machines & Web Access (`remote_machines`) | palette; Settings › Machines · `actions.odin:599` | OK | — |  |
| `machine_add` | Menu File; palette; Settings › Machines & Web Access (`machine_add`) | Menu File (`menubar.odin:76`); palette; Settings › Machines · `actions.odin:604`; Settings › Machines add form (`settings.lua:476-481`); Bridge "This Mac" menu when machines exist (`sidebar.lua:261-262`) | PARTIAL | — | Opens Settings on the last-used section, not Machines (`actions.odin:604-608`); legacy opened the add form directly (`machine_add_open`). |
| `machine_remove` | palette | id removed from `src/actions.odin`; Settings › Machines Remove (`settings.lua:127`), machine menu Remove… (`sidebar.lua:275`) | OK | — | Adapted: no palette row. |
| `machine_connect` | palette | id removed from `src/actions.odin`; Settings › Machines Connect (`settings.lua:118-119`), machine menu (`sidebar.lua:269`), Fleet Reconnect (`fleet.lua:37-38`) | OK | n/a (User_Here; web disabled `settings.lua:118`, as v0.25.0 refused it) | Adapted: no palette row. |
| `machines_settings` | palette | palette · `actions.odin:610` | PARTIAL | — | Opens Settings on the last-used section; legacy opened Machines (`settings_page_open(.Machines)`). |
| `use_previous_core` | palette | palette · `actions.odin:614` | OK | — |  |
| `keep_sessions` | palette; Settings › Sessions, Folders & Safety (`keep_sessions`) | palette; Settings › Sessions & files · `actions.odin:617` | OK | — |  |
| `restart_session_holder` | palette | palette · `actions.odin:622` | OK | — |  |
| `detach_window` | palette | palette · `actions.odin:627` | OK | — |  |
| `attach_window` | palette | palette · `actions.odin:630` | OK | — |  |
| `tidy_projects` | palette; Settings › Sessions, Folders & Safety (`tidy_projects`) | palette; Settings › Sessions & files · `actions.odin:633` | OK | — |  |
| `check_updates` | Menu Deckhand; palette; Settings › General & Appearance (`update_checks`) | Menu Deckhand (`menubar.odin:55`); palette; Settings › Appearance › Updates · `actions.odin:637`; update bar (`update_bar.lua:18-31`), Settings › Appearance › Updates (`settings.lua:167-190`) | OK | — |  |
| `update_checks` | palette; Settings › General & Appearance (`update_checks`) | palette; Settings › Appearance › Updates · `actions.odin:641`; update bar (`update_bar.lua:18-31`), Settings › Appearance › Updates (`settings.lua:167-190`) | OK | — |  |
| `update_install` | palette | palette · `actions.odin:644`; update bar (`update_bar.lua:18-31`), Settings › Appearance › Updates (`settings.lua:167-190`) | OK | — |  |
| `reload_all_pi` | palette; Settings › Sessions, Folders & Safety (`reload_all_pi`) | palette; Settings › Sessions & files · `actions.odin:649`; Settings › Sessions & files Reload/Restart (`settings.lua:519-521`); tab tools Reload (`work.lua:121-129`) | OK | — |  |
| `restart_updated_pi` | palette | palette · `actions.odin:653`; tab tools Reload / Restart to update (`work.lua:121-129`), Claude reload bar (`work.lua:207-231`) | OK | OK |  |
| `restart_changed_claude` | palette | palette · `actions.odin:658`; tab tools Reload / Restart to update (`work.lua:121-129`), Claude reload bar (`work.lua:207-231`) | OK | OK |  |
| `restart_updated_claude` | palette | palette · `actions.odin:662`; tab tools Reload / Restart to update (`work.lua:121-129`), Claude reload bar (`work.lua:207-231`) | OK | OK |  |
| `restart_all_claude` | palette; Settings › Sessions, Folders & Safety (`restart_all_claude`) | palette; Settings › Sessions & files · `actions.odin:666`; Settings › Sessions & files Reload/Restart (`settings.lua:519-521`); tab tools Reload (`work.lua:121-129`) | OK | — |  |
| `add_project` | Menu File; palette | Menu File (`menubar.odin:74`); palette · `actions.odin:670`; navigator "Open folder…" (`navigation.lua:15-16`), Bridge drop (`root.lua:199-203`), phone Bridge "Open Folder" (`bridge.lua:26`) | OK | OK | Web uses a typed path, as before. |
| `rename_project` | palette | palette · `actions.odin:674`; picker project menu Pin/Hide/Rename (`picker.lua:256-273`); row menu Rename project (`sidebar.lua:338-339`) | OK | OK | Projects moved from the navigator tree into the New Session picker library. |
| `filter` | Menu Edit; ⌥⇧⌘F; palette | Menu Edit (`menubar.odin:108`); ⌥⇧⌘F; palette · `actions.odin:683`; focuses `deckhand.sidebar` field (`actions.odin:682-685`, `sidebar.lua:389`) | PARTIAL | PARTIAL | Legacy filtered projects and sessions (including saved history); the Bridge field only matches open sessions ("Find open sessions"); projects are searched in the picker. Phone has no filter field at all (compact sidebar is a tab strip, `sidebar.lua:411-424`). |
| `search_project` | Menu Edit; ⇧⌘F; palette | Menu Edit (`menubar.odin:106`); ⇧⌘F; palette · `actions.odin:862`; IDE "Find in project ⇧⌘F" (`ide.lua:267`), `deckhand.project_search` (`project_search.lua:7`) | OK | — | Mac only (the Lua search reply is refused on web, `ui_host_bridge.odin:1278`). |
| `clear_filter` | palette | palette · `actions.odin:687`; Esc in the Bridge field (`sidebar.lua:389-390`, `:434`) | BROKEN | PARTIAL | `make` is enabled only while the core filter is set (`actions.odin:687-690`), but the Bridge filter is local Lua state (`sidebar.lua:389-390`, `:434`): the palette row is always disabled and never clears what the user typed. |
| `quick_running` | palette | palette · `actions.odin:691`; no Lua reader | BROKEN | PARTIAL | Toggles core `Set_Filter` running/waiting/pinned flags that no view projects (`src/core/ui_view.odin:154-157` sends only view, sort, show_hidden); the Bridge pills All/Needs you/Working are local Lua state (`sidebar.lua:218-229`, `:436-439`); there is no Pinned-only filter. Web: legacy chips Running/Waiting/Pinned (`Sidebar.tsx:70-72` @v0.25.0) → desktop web has the local pills, phone only All/Needs you/Hidden (`session_actions.lua:22-33`). Fix: project `only_*` and drive the pills from them, or retire the actions. |
| `quick_waiting` | palette | palette · `actions.odin:692`; no Lua reader | BROKEN | PARTIAL | Toggles core `Set_Filter` running/waiting/pinned flags that no view projects (`src/core/ui_view.odin:154-157` sends only view, sort, show_hidden); the Bridge pills All/Needs you/Working are local Lua state (`sidebar.lua:218-229`, `:436-439`); there is no Pinned-only filter. Web: legacy chips Running/Waiting/Pinned (`Sidebar.tsx:70-72` @v0.25.0) → desktop web has the local pills, phone only All/Needs you/Hidden (`session_actions.lua:22-33`). Fix: project `only_*` and drive the pills from them, or retire the actions. |
| `quick_pinned` | palette | palette · `actions.odin:693`; no Lua reader | BROKEN | PARTIAL | Toggles core `Set_Filter` running/waiting/pinned flags that no view projects (`src/core/ui_view.odin:154-157` sends only view, sort, show_hidden); the Bridge pills All/Needs you/Working are local Lua state (`sidebar.lua:218-229`, `:436-439`); there is no Pinned-only filter. Web: legacy chips Running/Waiting/Pinned (`Sidebar.tsx:70-72` @v0.25.0) → desktop web has the local pills, phone only All/Needs you/Hidden (`session_actions.lua:22-33`). Fix: project `only_*` and drive the pills from them, or retire the actions. |
| `show_hidden` | palette | palette · `actions.odin:694`; Bridge pills/Sort/eye (`sidebar.lua:223-236`); phone `session_actions.lua:22-33` | OK | OK |  |
| `pin_project` | palette | palette · `actions.odin:695`; picker project menu Pin/Hide/Rename (`picker.lua:256-273`); row menu Rename project (`sidebar.lua:338-339`) | OK | OK | Projects moved from the navigator tree into the New Session picker library. |
| `unpin_project` | palette | palette · `actions.odin:700`; picker project menu Pin/Hide/Rename (`picker.lua:256-273`); row menu Rename project (`sidebar.lua:338-339`) | OK | OK | Projects moved from the navigator tree into the New Session picker library. |
| `hide_project` | palette | palette · `actions.odin:705`; picker project menu Pin/Hide/Rename (`picker.lua:256-273`); row menu Rename project (`sidebar.lua:338-339`) | OK | OK | Projects moved from the navigator tree into the New Session picker library. |
| `pin_session` | palette | palette · `actions.odin:710`; Bridge row menu Pin/Hide/Mark as unread (`sidebar.lua:322-334`); phone `session_actions.lua:46-56` | OK | OK |  |
| `unpin_session` | palette | palette · `actions.odin:715`; Bridge row menu Pin/Hide/Mark as unread (`sidebar.lua:322-334`); phone `session_actions.lua:46-56` | OK | OK |  |
| `hide_session` | palette | palette · `actions.odin:720`; Bridge row menu Pin/Hide/Mark as unread (`sidebar.lua:322-334`); phone `session_actions.lua:46-56` | OK | OK |  |
| `sort_projects` | palette | palette · `actions.odin:725`; picker Sort menu (`picker.lua:245-251`) | OK | OK |  |
| `sort_sessions` | palette | palette · `actions.odin:726`; Bridge pills/Sort/eye (`sidebar.lua:223-236`); phone `session_actions.lua:22-33` | OK | OK |  |
| `sort_chats` | palette | palette · `actions.odin:727`; no Lua reader | BROKEN | MISSING | Steps `sidebar.sort[.Chats]`, which no view projects (`ui_view.odin` sends only Projects `:57` and Sessions `:156`); `chats.lua` never sorts. The palette row detail changes but no list does. Web: legacy CHATS header Sort (`Sidebar.tsx:210` @v0.25.0) has no Lua equivalent. |
| `quit` | Menu Deckhand; ⌘Q; palette | Menu Deckhand (`menubar.odin:65`); ⌘Q; palette · `actions.odin:728` | OK | — |  |
| `quit_stop_sessions` | Menu Deckhand; palette | Menu Deckhand (`menubar.odin:66`); palette · `actions.odin:729` | OK | — |  |
| `text_bigger` | Menu View; ⌘+; palette; Settings › General & Appearance (`term_text`) | Menu View (`menubar.odin:141`); ⌘+; palette; Settings › Appearance · `actions.odin:731`; Settings › Appearance stepper (`settings.lua:448-452`) | OK | OK | Web: per-browser ⌘= ⌘− ⌘0 kept (`web/src/app/App.tsx:181-184`). |
| `text_smaller` | Menu View; ⌘−; palette; Settings › General & Appearance (`term_text`) | Menu View (`menubar.odin:142`); ⌘−; palette; Settings › Appearance · `actions.odin:736`; Settings › Appearance stepper (`settings.lua:448-452`) | OK | OK | Web: per-browser ⌘= ⌘− ⌘0 kept (`web/src/app/App.tsx:181-184`). |
| `text_reset` | Menu View; ⌘0; palette; Settings › General & Appearance (`term_text`) | Menu View (`menubar.odin:143`); ⌘0; palette; Settings › Appearance · `actions.odin:741`; Settings › Appearance stepper (`settings.lua:448-452`) | OK | OK | Web: per-browser ⌘= ⌘− ⌘0 kept (`web/src/app/App.tsx:181-184`). |
| `split_right` | Menu Window; ⌘D; palette | Menu Window (`menubar.odin:168`); ⌘D; palette · `actions.odin:746`; address-bar pane menu and tab menu (`work.lua:442-446`, `:91-92`) | OK | — |  |
| `split_down` | Menu Window; ⇧⌘D; palette | Menu Window (`menubar.odin:169`); ⇧⌘D; palette · `actions.odin:747`; address-bar pane menu and tab menu (`work.lua:442-446`, `:91-92`) | OK | — |  |
| `close_pane` | Menu Window; ⇧⌘W; palette | Menu Window (`menubar.odin:170`); ⇧⌘W; palette · `actions.odin:748` | OK | — |  |
| `equalize_panes` | Menu Window; palette | Menu Window (`menubar.odin:171`); palette · `actions.odin:753` | OK | — |  |
| `zoom_pane` | Menu Window; ⇧⌘↩; palette | Menu Window (`menubar.odin:172`); ⇧⌘↩; palette · `actions.odin:759`; address-bar pane menu and tab menu (`work.lua:442-446`, `:91-92`) | OK | — |  |
| `focus_pane_left` | Menu Window; ⌃⌘←; palette | Menu Window (`menubar.odin:173`); ⌃⌘←; palette · `actions.odin:760` | OK | — |  |
| `focus_pane_right` | Menu Window; ⌃⌘→; palette | Menu Window (`menubar.odin:174`); ⌃⌘→; palette · `actions.odin:761` | OK | — |  |
| `focus_pane_up` | Menu Window; ⌃⌘↑; palette | Menu Window (`menubar.odin:175`); ⌃⌘↑; palette · `actions.odin:762` | OK | — |  |
| `focus_pane_down` | Menu Window; ⌃⌘↓; palette | Menu Window (`menubar.odin:176`); ⌃⌘↓; palette · `actions.odin:763` | OK | — |  |
| `move_tab_left` | Menu Window; ⌃⇧⌘←; palette | Menu Window (`menubar.odin:177`); ⌃⇧⌘←; palette · `actions.odin:764` | OK | — |  |
| `move_tab_right` | Menu Window; ⌃⇧⌘→; palette | Menu Window (`menubar.odin:178`); ⌃⇧⌘→; palette · `actions.odin:765` | OK | — |  |
| `move_tab_up` | Menu Window; ⌃⇧⌘↑; palette | Menu Window (`menubar.odin:179`); ⌃⇧⌘↑; palette · `actions.odin:766` | OK | — |  |
| `move_tab_down` | Menu Window; ⌃⇧⌘↓; palette | Menu Window (`menubar.odin:180`); ⌃⇧⌘↓; palette · `actions.odin:767` | OK | — |  |
| `next_tab` | Menu Window; ⇧⌘]; palette | Menu Window (`menubar.odin:156`); ⇧⌘]; palette · `actions.odin:769` | OK | — |  |
| `prev_tab` | Menu Window; ⇧⌘[; palette | Menu Window (`menubar.odin:157`); ⇧⌘[; palette · `actions.odin:770` | OK | — |  |
| `tab_1` | Menu Window; ⌘1 | Menu Window (`menubar.odin:158`); ⌘1 · `actions.odin:771` | OK | — |  |
| `tab_2` | Menu Window; ⌘2 | Menu Window (`menubar.odin:159`); ⌘2 · `actions.odin:772` | OK | — |  |
| `tab_3` | Menu Window; ⌘3 | Menu Window (`menubar.odin:160`); ⌘3 · `actions.odin:773` | OK | — |  |
| `tab_4` | Menu Window; ⌘4 | Menu Window (`menubar.odin:161`); ⌘4 · `actions.odin:774` | OK | — |  |
| `tab_5` | Menu Window; ⌘5 | Menu Window (`menubar.odin:162`); ⌘5 · `actions.odin:775` | OK | — |  |
| `tab_6` | Menu Window; ⌘6 | Menu Window (`menubar.odin:163`); ⌘6 · `actions.odin:776` | OK | — |  |
| `tab_7` | Menu Window; ⌘7 | Menu Window (`menubar.odin:164`); ⌘7 · `actions.odin:777` | OK | — |  |
| `tab_8` | Menu Window; ⌘8 | Menu Window (`menubar.odin:165`); ⌘8 · `actions.odin:778` | OK | — |  |
| `tab_9` | Menu Window; ⌘9 | Menu Window (`menubar.odin:166`); ⌘9 · `actions.odin:779` | OK | — |  |
| `next_session` | Menu Window; ⌥⌘↓; palette | Menu Window (`menubar.odin:182`); ⌥⌘↓; palette · `actions.odin:780` | OK | — |  |
| `prev_session` | Menu Window; ⌥⌘↑; palette | Menu Window (`menubar.odin:183`); ⌥⌘↑; palette · `actions.odin:781` | OK | — |  |
| `next_needing_you` | Menu Window; ⌥⌘A; palette | Menu Window (`menubar.odin:184`); ⌥⌘A; palette · `actions.odin:783`; Bridge Next (`bridge.lua:76`), Fleet Next (`fleet.lua:67`) | OK | OK |  |
| `prev_needing_you` | Menu Window; ⌥⇧⌘A; palette | Menu Window (`menubar.odin:185`); ⌥⇧⌘A; palette · `actions.odin:784` | OK | — |  |
| `peek_next_needing_you` | Menu Window; ⌃⌥⌘A; palette | Menu Window (`menubar.odin:186`); ⌃⌥⌘A; palette · `actions.odin:872`; Fleet overlay peek (`fleet.lua:46-62`, `root.lua:178`) | OK | — | Legacy Peek drew over the centre; now a Fleet dialog row with Peek. |
| `mark_unread` | Menu Window; ⇧⌘U; palette | Menu Window (`menubar.odin:195`); ⇧⌘U; palette · `actions.odin:786`; Bridge row menu Pin/Hide/Mark as unread (`sidebar.lua:322-334`); phone `session_actions.lua:46-56` | OK | OK |  |
| `mark_all_read` | Menu Window; ⌥⇧⌘U; palette | Menu Window (`menubar.odin:196`); ⌥⇧⌘U; palette · `actions.odin:788` | OK | — |  |
| `recent_session` | Menu Window; ⌥⌘`; palette | Menu Window (`menubar.odin:187`); ⌥⌘`; palette · `actions.odin:791` | OK | — |  |
| `least_recent_session` | Menu Window; ⌥⇧⌘`; palette | Menu Window (`menubar.odin:188`); ⌥⇧⌘`; palette · `actions.odin:792` | OK | — |  |
| `session_1` | Menu Window; ⌥⌘1; palette | Menu Window (`menubar.odin:189`); ⌥⌘1; palette · `actions.odin:794` | PARTIAL | — | UNVERIFIED order: `session_nth` uses `core.sidebar_open()` (`actions.odin:1062-1066`) but the Bridge orders rows by Pinned/Recent/Lua sort/grouping (`sidebar.lua:138-199`); there is no numbered "Open" section, so ⌥⌘N may not match the Nth visible row. |
| `session_2` | Menu Window; ⌥⌘2; palette | Menu Window (`menubar.odin:190`); ⌥⌘2; palette · `actions.odin:795` | PARTIAL | — | UNVERIFIED order: `session_nth` uses `core.sidebar_open()` (`actions.odin:1062-1066`) but the Bridge orders rows by Pinned/Recent/Lua sort/grouping (`sidebar.lua:138-199`); there is no numbered "Open" section, so ⌥⌘N may not match the Nth visible row. |
| `session_3` | Menu Window; ⌥⌘3; palette | Menu Window (`menubar.odin:191`); ⌥⌘3; palette · `actions.odin:796` | PARTIAL | — | UNVERIFIED order: `session_nth` uses `core.sidebar_open()` (`actions.odin:1062-1066`) but the Bridge orders rows by Pinned/Recent/Lua sort/grouping (`sidebar.lua:138-199`); there is no numbered "Open" section, so ⌥⌘N may not match the Nth visible row. |
| `session_4` | Menu Window; ⌥⌘4; palette | Menu Window (`menubar.odin:192`); ⌥⌘4; palette · `actions.odin:797` | PARTIAL | — | UNVERIFIED order: `session_nth` uses `core.sidebar_open()` (`actions.odin:1062-1066`) but the Bridge orders rows by Pinned/Recent/Lua sort/grouping (`sidebar.lua:138-199`); there is no numbered "Open" section, so ⌥⌘N may not match the Nth visible row. |
| `session_5` | Menu Window; ⌥⌘5; palette | Menu Window (`menubar.odin:193`); ⌥⌘5; palette · `actions.odin:798` | PARTIAL | — | UNVERIFIED order: `session_nth` uses `core.sidebar_open()` (`actions.odin:1062-1066`) but the Bridge orders rows by Pinned/Recent/Lua sort/grouping (`sidebar.lua:138-199`); there is no numbered "Open" section, so ⌥⌘N may not match the Nth visible row. |
| `session_6` | Menu Window; ⌥⌘6; palette | Menu Window (`menubar.odin:194`); ⌥⌘6; palette · `actions.odin:799` | PARTIAL | — | UNVERIFIED order: `session_nth` uses `core.sidebar_open()` (`actions.odin:1062-1066`) but the Bridge orders rows by Pinned/Recent/Lua sort/grouping (`sidebar.lua:138-199`); there is no numbered "Open" section, so ⌥⌘N may not match the Nth visible row. |
| `user_guide` | Menu Help; palette | Menu Help (`menubar.odin:201`); palette · `actions.odin:801` | OK | — |  |
| `markdown_preview` | Menu View; ⇧⌘V; palette | Menu View (`menubar.odin:125`); ⇧⌘V; palette · `actions.odin:807`; tab tools Source switch (`work.lua:136`), IDE Source toggle (`ide.lua:316`) | OK | — |  |
| `markdown_edit` | palette | palette · `actions.odin:820`; native editor toolbar (`editor_view.odin:1297-1319`) | OK | — |  |
| `machine_open_page` | palette | id removed from `src/actions.odin`; Settings › Machines Open page… (`settings.lua:125-136`), machine menu (`sidebar.lua:272`) | OK | — | Adapted: no palette row. |
| `new_app_tab` | palette | id removed from `src/actions.odin`; New tab › New app tab… (`work.lua:330-333`), palette "New app tab…" (`palette.lua:81-83`), Settings › Sessions & files (`settings.lua:721-722`) | OK | — |  |
| `app_inspect` | palette | palette · `actions.odin:827`; native app tab Inspect button (`app_tab.odin:1589`) | OK | — |  |
| `open_file` | Menu File; ⌘P; palette | Menu File (`menubar.odin:77`); ⌘P; palette · `actions.odin:836`; palette file rows (`palette.lua:100-105`) | PARTIAL | — | ⌘P lists at most 500 project entries, breadth first (`ui_view.odin:787`, `:901-950`), matched by plain substrings (`palette.lua:26-33`); legacy `editor_finder` fuzzy-matched every project file. Deep files in large repos cannot be found. |
| `save_file` | Menu File; ⌘S; palette | Menu File (`menubar.odin:84`); ⌘S; palette · `actions.odin:840`; IDE Save button (`ide.lua:323`) | OK | — |  |
| `find_in_file` | Menu Edit; ⌘F; palette | Menu Edit (`menubar.odin:96`); ⌘F; palette · `actions.odin:845`; IDE doc bar search icon (`ide.lua:319`); native find bar | OK | — |  |
| `term_find` | Menu Edit; palette | Menu Edit (`menubar.odin:101`); palette · `actions.odin:852`; native terminal find bar (`term_search.odin`) | OK | — |  |
| `term_prev_prompt` | Menu Edit; ⇧⌘↑; palette | Menu Edit (`menubar.odin:102`); ⇧⌘↑; palette · `actions.odin:856`; native terminal find bar (`term_search.odin`) | OK | — |  |
| `term_next_prompt` | Menu Edit; ⇧⌘↓; palette | Menu Edit (`menubar.odin:103`); ⇧⌘↓; palette · `actions.odin:859`; native terminal find bar (`term_search.odin`) | OK | — |  |
| `goto_line` | Menu Edit; ⌘L; palette | Menu Edit (`menubar.odin:104`); ⌘L; palette · `actions.odin:883`; palette `:` (`palette.lua:55`); native goto bar | OK | — |  |
| `goto_symbol` | Menu Edit; ⇧⌘O; palette | Menu Edit (`menubar.odin:105`); ⇧⌘O; palette · `actions.odin:865`; IDE Outline "Go to symbol…" (`ide.lua`); native outline popup (`editor_view.odin:1434`); shared `@` palette (`palette.lua`); web and phone jump in `WebEditor.tsx` from Document Service symbols | OK | — |  |
| `select_next_occurrence` | palette | palette · `actions.odin:893` | OK | — |  |
| `select_all_occurrences` | Menu Edit; ⇧⌘L; palette | Menu Edit (`menubar.odin:94`); ⇧⌘L; palette · `actions.odin:901` | OK | — |  |
| `add_cursor_above` | palette | palette · `actions.odin:909` | OK | — |  |
| `add_cursor_below` | palette | palette · `actions.odin:917` | OK | — |  |
| `toggle_wrap` | palette | palette · `actions.odin:925`; native editor toolbar (`editor_view.odin:1297-1319`) | OK | — |  |
| `diff_head` | palette | palette · `actions.odin:933`; native editor toolbar (`editor_view.odin:1297-1319`) | OK | — |  |
| `show_tool_library` | New | View › Tool library; Settings › Tool library; palette; Library in both project views | OK | — | Global checklist and Compare projects. |
| `show_files` | Menu View; ⇧⌘E; palette | Menu View (`menubar.odin:116`); ⇧⌘E; palette · `actions.odin:954`; Work mode tabs Sessions/IDE (`work.lua:26`, `:437-444`) | OK | — |  |
| `deck_view` | Menu View; ⇧⌘\\; palette | Menu View (`menubar.odin:114`); ⇧⌘\\; palette · `actions.odin:940`; Bridge Deck (`bridge.lua:27`, `:94`) | OK | OK |  |
| `attention_view` | Menu View; ⌥⌘.; palette | Menu View (`menubar.odin:113`); ⌥⌘.; palette · `actions.odin:946`; Bridge pills/Sort/eye (`sidebar.lua:223-236`); phone `session_actions.lua:22-33` | OK | OK |  |
| `show_sessions` | Menu View; palette | Menu View (`menubar.odin:112`); palette · `actions.odin:950`; Work mode tabs Sessions/IDE (`work.lua:26`, `:437-444`) | OK | — |  |
| `files_new_file` | palette | id removed from `src/actions.odin`; IDE File button (`ide.lua:150`, `:211-212`) | OK | — | Adapted: no palette row. |
| `files_new_folder` | palette | id removed from `src/actions.odin`; IDE Folder button (`ide.lua:151`, `:213`) | OK | — | Adapted: no palette row. |
| `files_collapse_all` | palette | palette · `actions.odin:961` | OK | — | Palette only; the IDE explorer has no Collapse-all button. |
| `files_toggle_ignored` | palette | palette · `actions.odin:967`; IDE toolbar Refresh / Show ignored (`ide.lua:152-154`), Reveal in Finder (`ide.lua:225`) | OK | — |  |
| `files_refresh` | palette | palette · `actions.odin:972`; IDE toolbar Refresh / Show ignored (`ide.lua:152-154`), Reveal in Finder (`ide.lua:225`) | OK | — |  |
| `files_reveal_finder` | palette | palette · `actions.odin:981`; IDE toolbar Refresh / Show ignored (`ide.lua:152-154`), Reveal in Finder (`ide.lua:225`) | OK | — |  |
| `files_reveal_active` | palette | palette · `actions.odin:878`; IDE open-file row (`ide.lua:412`) | OK | — |  |
| `settings_refresh` | palette | palette · `actions.odin:988` | OK | — |  |
| `reveal_file` | palette | palette · `actions.odin:999`; native editor toolbar (`editor_view.odin:1297-1319`) | OK | — |  |
| `restart_without_mods` | palette | palette · `actions.odin:1004` | PARTIAL | — | Palette only. Legacy Settings › Extensions & Mods had a "Restart without mods" button; Safety › Mods has Pause/Resume and Reload all only (`settings.lua:237-265`). |

## 2. Menu bar (114 leaf items in v0.25.0)

All are in `src/menubar.odin` `MENUBAR` with the same id or action, in the same menu. The 8
AppKit natives and the 9 key items are unchanged. The key items are undo, redo, cut, copy, paste,
select_all, find_replace, find_next and find_prev; they now also target Lua fields
(`menubar.odin:220`). An action item's status is its action's (§1).

| Menu | Item | Id / action | Kind | Legacy `menubar.odin` line @v0.25.0 | New `src/menubar.odin` line | Status | Note |
|---|---|---|---|---|---|---|---|
| Deckhand | About Deckhand | `about` | AppKit native | 54 | 54 | OK |  |
| Deckhand | Check for Updates… | `check_updates` | action | 55 | 55 | OK |  |
| Deckhand | Settings… | `settings` | action | 57 | 57 | OK |  |
| Deckhand | setup | `setup` | action | 58 | 58 | OK |  |
| Deckhand | Hide Deckhand | `hide` | AppKit native | 60 | 61 | OK |  |
| Deckhand | Hide others | `hide_others` | AppKit native | 61 | 62 | OK |  |
| Deckhand | Show all | `show_all` | AppKit native | 62 | 63 | OK |  |
| Deckhand | Quit Deckhand | `quit` | action | 64 | 65 | OK |  |
| Deckhand | Quit Deckhand and Stop All Sessions… | `quit_stop_sessions` | action | 65 | 66 | OK |  |
| File | New chat | `new_chat` | action | 68 | 69 | OK |  |
| File | New session in project | `new_session` | action | 69 | 70 | OK |  |
| File | New shell tab | `new_shell_tab` | action | 70 | 71 | OK |  |
| File | New Claude tab | `new_claude_tab` | action | 71 | 72 | OK |  |
| File | New browser tab | `new_browser_tab` | action | 72 | 73 | OK |  |
| File | Add project… | `add_project` | action | 73 | 74 | OK |  |
| File | machine_add | `machine_add` | action | 74 | 76 | PARTIAL | see action `machine_add` |
| File | Open file… | `open_file` | action | 75 | 77 | PARTIAL | see action `open_file` |
| File | Close tab | `close_tab` | action | 77 | 79 | OK |  |
| File | Restart session | `restart_session` | action | 78 | 80 | OK |  |
| File | Close session | `close_session` | action | 79 | 81 | OK |  |
| File | Reopen closed tab | `reopen_closed_tab` | action | 80 | 82 | OK |  |
| File | Save | `save_file` | action | 82 | 84 | OK |  |
| Edit | Undo | `undo` | key item | 85 | 87 | OK |  |
| Edit | Redo | `redo` | key item | 86 | 88 | OK |  |
| Edit | Cut | `cut` | key item | 88 | 90 | OK |  |
| Edit | Copy | `copy` | key item | 89 | 91 | OK |  |
| Edit | Paste | `paste` | key item | 90 | 92 | OK |  |
| Edit | Select all | `select_all` | key item | 91 | 93 | OK |  |
| Edit | Select all occurrences | `select_all_occurrences` | action | 92 | 94 | OK |  |
| Edit | Find… | `find_in_file` | action | 94 | 96 | OK |  |
| Edit | Find and replace… | `find_replace` | key item | 95 | 97 | OK |  |
| Edit | Find next | `find_next` | key item | 96 | 98 | OK |  |
| Edit | Find previous | `find_prev` | key item | 97 | 99 | OK |  |
| Edit | Find in page | `browser_find` | action | 98 | 100 | OK |  |
| Edit | Find in terminal | `term_find` | action | 99 | 101 | OK |  |
| Edit | Previous prompt | `term_prev_prompt` | action | 100 | 102 | OK |  |
| Edit | Next prompt | `term_next_prompt` | action | 101 | 103 | OK |  |
| Edit | Search in project… | `search_project` | action | 102 | 106 | OK |  |
| Edit | Go to line… | `goto_line` | action | 103 | 104 | OK |  |
| Edit | Go to symbol… | `goto_symbol` | action | 104 | 105 | OK |  |
| Edit | Filter projects and sessions | `filter` | action | 106 | 108 | PARTIAL | see action `filter` |
| View | Toggle left column | `toggle_left` | action | 109 | 111 | OK |  |
| View | Sessions | `show_sessions` | action | 110 | 112 | OK |  |
| View | Attention view | `attention_view` | action | 111 | 113 | OK |  |
| View | Deck view | `deck_view` | action | 112 | 114 | OK |  |
| View | Files | `show_files` | action | 113 | 116 | OK |  |
| View | Settings | `settings_tab` | alias of `settings` | 114 | 115 | OK |  |
| View | Tool library | `show_tool_library` | action | — | `menubar.odin` | OK | Opens Settings, distinct from Project tools. |
| View | Jobs | `show_jobs` | action | 115 | 117 | OK |  |
| View | Show changes | `changes_open` | action | 116 | 119 | OK |  |
| View | Toggle right panels | `toggle_right` | action | 117 | 120 | OK |  |
| View | Command palette | `palette` | action | 119 | 122 | OK |  |
| View | Notifications | `notifications` | action | 120 | 123 | OK |  |
| View | Toggle Atlas | `toggle_agent` | action | 121 | 124 | OK |  |
| View | Markdown preview | `markdown_preview` | action | 122 | 125 | OK |  |
| View › Appearance | System | `appearance_system` | action | 125 | 128 | OK |  |
| View › Appearance | Light | `appearance_light` | action | 126 | 129 | OK |  |
| View › Appearance | Dark | `appearance_dark` | action | 127 | 130 | OK |  |
| View › Look | Graphite | `look_graphite` | action | 130 | 134 | OK |  |
| View › Look | Warm | `look_warm` | action | 131 | 135 | OK |  |
| View › Look | Ghostty | `look_ghostty` | action | 132 | 136 | OK |  |
| View | reduce_motion | `reduce_motion` | action | 134 | 138 | OK |  |
| View | dim_panes | `dim_panes` | action | 135 | 139 | OK |  |
| View | Bigger text | `text_bigger` | action | 137 | 141 | OK |  |
| View | Smaller text | `text_smaller` | action | 138 | 142 | OK |  |
| View | Actual text size | `text_reset` | action | 139 | 143 | OK |  |
| View | Zoom page in | `browser_zoom_in` | action | 141 | 145 | OK |  |
| View | Zoom page out | `browser_zoom_out` | action | 142 | 146 | OK |  |
| View | Page actual size | `browser_zoom_reset` | action | 143 | 147 | OK |  |
| View | Developer tools | `browser_devtools` | action | 144 | 148 | OK |  |
| View | Enter full screen | `full_screen` | AppKit native | 146 | 150 | OK |  |
| Window | Minimize | `minimize` | AppKit native | 149 | 153 | OK |  |
| Window | Zoom | `zoom` | AppKit native | 150 | 154 | OK |  |
| Window | Next tab | `next_tab` | action | 152 | 156 | OK |  |
| Window | Previous tab | `prev_tab` | action | 153 | 157 | OK |  |
| Window | Tab 1 | `tab_1` | action | 154 | 158 | OK |  |
| Window | Tab 2 | `tab_2` | action | 155 | 159 | OK |  |
| Window | Tab 3 | `tab_3` | action | 156 | 160 | OK |  |
| Window | Tab 4 | `tab_4` | action | 157 | 161 | OK |  |
| Window | Tab 5 | `tab_5` | action | 158 | 162 | OK |  |
| Window | Tab 6 | `tab_6` | action | 159 | 163 | OK |  |
| Window | Tab 7 | `tab_7` | action | 160 | 164 | OK |  |
| Window | Tab 8 | `tab_8` | action | 161 | 165 | OK |  |
| Window | Tab 9 | `tab_9` | action | 162 | 166 | OK |  |
| Window | Split pane right | `split_right` | action | 164 | 168 | OK |  |
| Window | Split pane down | `split_down` | action | 165 | 169 | OK |  |
| Window | Close pane (its tabs stay) | `close_pane` | action | 166 | 170 | OK |  |
| Window | Even out panes | `equalize_panes` | action | 167 | 171 | OK |  |
| Window | Zoom pane | `zoom_pane` | action | 168 | 172 | OK |  |
| Window | Focus pane left | `focus_pane_left` | action | 169 | 173 | OK |  |
| Window | Focus pane right | `focus_pane_right` | action | 170 | 174 | OK |  |
| Window | Focus pane up | `focus_pane_up` | action | 171 | 175 | OK |  |
| Window | Focus pane down | `focus_pane_down` | action | 172 | 176 | OK |  |
| Window | Move tab to the pane left | `move_tab_left` | action | 173 | 177 | OK |  |
| Window | Move tab to the pane right | `move_tab_right` | action | 174 | 178 | OK |  |
| Window | Move tab to the pane above | `move_tab_up` | action | 175 | 179 | OK |  |
| Window | Move tab to the pane below | `move_tab_down` | action | 176 | 180 | OK |  |
| Window | Next session | `next_session` | action | 178 | 182 | OK |  |
| Window | Previous session | `prev_session` | action | 179 | 183 | OK |  |
| Window | Next needing you | `next_needing_you` | action | 180 | 184 | OK |  |
| Window | Previous needing you | `prev_needing_you` | action | 181 | 185 | OK |  |
| Window | Peek at next needing you | `peek_next_needing_you` | action | 182 | 186 | OK |  |
| Window | Recent session | `recent_session` | action | 183 | 187 | OK |  |
| Window | Least recent session | `least_recent_session` | action | 184 | 188 | OK |  |
| Window | Go to open session 1 | `session_1` | action | 185 | 189 | PARTIAL | see action `session_1` |
| Window | Go to open session 2 | `session_2` | action | 186 | 190 | PARTIAL | see action `session_2` |
| Window | Go to open session 3 | `session_3` | action | 187 | 191 | PARTIAL | see action `session_3` |
| Window | Go to open session 4 | `session_4` | action | 188 | 192 | PARTIAL | see action `session_4` |
| Window | Go to open session 5 | `session_5` | action | 189 | 193 | PARTIAL | see action `session_5` |
| Window | Go to open session 6 | `session_6` | action | 190 | 194 | PARTIAL | see action `session_6` |
| Window | Mark as unread | `mark_unread` | action | 191 | 195 | OK |  |
| Window | Mark all sessions as read | `mark_all_read` | action | 192 | 196 | OK |  |
| Window | Bring all to front | `front` | AppKit native | 194 | 198 | OK |  |
| Help | Deckhand user guide | `user_guide` | action | 197 | 201 | OK |  |
| Help | shortcuts | `shortcuts` | action | 198 | 202 | PARTIAL | see action `shortcuts` |

## 3. Extra shortcuts (`SHORTCUTS_EXTRA`, 14)

`SHORTCUTS_EXTRA` (`src/actions.odin:1146-1163`) is unchanged. Two checks still read it:
`src/docs_test.odin:28` (the GUIDE) and `src/menubar_test.odin:76`.

No UI reads it any more. v0.25.0's shortcuts sheet listed these rows (`src/ui_toolbar.odin:703`
@643a9c1d). The Lua Settings › Keyboard & Menus page builds its list from `MENUBAR` only
(`ui_host_bridge.odin:643-672`, `settings.lua:192-207`).

So every row below still works but is no longer listed in the app: **PARTIAL (not listed)**.

| Group | Shortcut | v0.25.0 | New handler (file:line) | Mac | Web/phone | Note |
|---|---|---|---|---|---|---|
| Terminal | ⌘⌫, ⌥⌫ | shortcuts sheet | `src/main.odin:931-936` (⌘⌫), terminal keys (⌥⌫) | PARTIAL | — | not listed in-app |
| Terminal | ⌘←, ⌘→ | shortcuts sheet | `src/main.odin:931-936` | PARTIAL | — | not listed in-app |
| Terminal | ⌥←, ⌥→ | shortcuts sheet | `term_key_down` (`src/main.odin:944`) | PARTIAL | — | not listed in-app |
| Terminal | ⌘-click, ⇧⌘-click | shortcuts sheet | `src/term_links.odin:678`, `src/main.odin:964` | PARTIAL | — | not listed in-app |
| Editor | ⌘/ | shortcuts sheet | `src/editor_view.odin:698` | PARTIAL | — | not listed in-app |
| Editor | ⌘D | shortcuts sheet | `src/editor_view.odin:683` | PARTIAL | — | not listed in-app |
| Editor | ⌥⌘↑, ⌥⌘↓ | shortcuts sheet | `src/editor_view.odin:704` | PARTIAL | — | not listed in-app |
| Editor | ⌥-click | shortcuts sheet | `editor_event` (native, kept) | PARTIAL | — | UNVERIFIED: mouse path not traced |
| Editor | ⌃G | shortcuts sheet | `src/editor_view.odin:721` | PARTIAL | — | not listed in-app |
| Editor | ⌘], ⌘[ | shortcuts sheet | `src/editor_view.odin:711-713` | PARTIAL | — | not listed in-app |
| Editor | ⌘↑, ⌘↓ | shortcuts sheet | `editor_event` (native, kept) | PARTIAL | — | not listed in-app |
| Deck view | ←→↑↓, ↩, Esc | shortcuts sheet | `deck.lua:33` (`focus_group nav = "grid"`) | PARTIAL | — | Arrows and ↩ come from the focus group. **UNVERIFIED:** Esc "back to the session" (legacy Deck view) has no handler in `deck.lua`. |
| Files tab | ⌘⌫ | shortcuts sheet | `ide.lua:177`, `:195`, `:226` (`shortcut = "cmd+backspace"`) | PARTIAL | — | not listed in-app |
| Files tab | F2 | shortcuts sheet | `ide.lua:193` (`shortcut = "f2"`) | PARTIAL | — | not listed in-app |

Fix: emit `SHORTCUTS_EXTRA` in the window's `menus` JSON, or as an extra group in it, and render
it on the Keyboard & Menus page.

## 4. Settings registry rows (77)

**Web:** v0.25.0's web client had no Settings page (W00 §3.5: "GAP, then same"), so there is no
web baseline to compare. On this branch the same dialog renders on web and phone:
- Rows whose command is `User_Here` show "Only you, at this Mac" (`settings.lua:209-211`, `:543`).
- The bespoke pages say the same.

Every row has a control and writes the same command it wrote in v0.25.0. The control branch is
`settings.lua:432-522` (`control()`). Rows are placed by `PLACE_BY_ID` / `PLACE_BY_SECTION`
(`settings.lua:34-44`).

The legacy 13 sections map onto 11 top-level pages and 14 sub-pages:

| Legacy section | New page |
|---|---|
| General & Appearance | Appearance, Appearance › Keyboard & Menus, Appearance › Updates, Safety |
| Sessions, Folders & Safety | Sessions & files, Safety › Confirmations |
| Atlas & Learning | Atlas, Atlas › Identity, models & memory, Safety (dials) |
| Extensions & Mods | Safety › Mods, Tool library |
| Machines & Web Access | Machines, Machines › Web & Phone |
| Policies & Guardrails | Safety › Policies & guardrails, Harnesses › Harness overlays |
| This project | Sessions & files › Configuration files |

| Setting id | Legacy section › card | Kind | New page (`settings.lua:5-44`) | Control (file:line) | Registry line (`src/core/settings_registry.odin`) | Mac | Note |
|---|---|---|---|---|---|---|---|
| `appearance` | General & Appearance | Choice | Appearance | `settings.lua:440-447` segmented choice | 146 | OK |  |
| `look` | General & Appearance | Choice | Appearance | `settings.lua:440-447` segmented choice | 147 | OK |  |
| `text_size` | General & Appearance | Choice | Appearance | `settings.lua:440-447` segmented choice | 148 | OK |  |
| `term_text` | General & Appearance | Stepper | Appearance | `settings.lua:448-452` − value + | 149 | OK |  |
| `reduce_motion` | General & Appearance | Switch | Appearance | `settings.lua:436-439` toggle | 150 | OK |  |
| `dim_panes` | General & Appearance | Switch | Appearance | `settings.lua:436-439` toggle | 151 | OK |  |
| `update_checks` | General & Appearance › Deckhand | Switch | Appearance › Updates | `settings.lua:436-439` toggle | 152 | OK |  |
| `setup` | General & Appearance › Deckhand | Button | Appearance | `settings.lua:509` Set up… | 153 | OK |  |
| `shortcuts` | General & Appearance › Deckhand | Button | Appearance › Keyboard & Menus | `settings.lua:510` + Keyboard page `:192-207` | 154 | PARTIAL | Lists menu shortcuts only; the 14 SHORTCUTS_EXTRA are no longer shown in-app (GUIDE still has them). |
| `control_token` | General & Appearance › Deckhand | Button | Safety | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 155 | OK |  |
| `keep_sessions` | Sessions, Folders & Safety › Running | Switch | Sessions & files | `settings.lua:436-439` toggle | 157 | OK |  |
| `separate_core` | Sessions, Folders & Safety › Running | Switch | Sessions & files | `settings.lua:436-439` toggle | 158 | OK |  |
| `tidy_projects` | Sessions, Folders & Safety › Running | Switch | Sessions & files | `settings.lua:436-439` toggle | 159 | OK |  |
| `main_folder` | Sessions, Folders & Safety › Folders | Button | Sessions & files | `settings.lua:511-516` Reveal + Change… | 160 | OK |  |
| `subfolders` | Sessions, Folders & Safety › Folders | List | Sessions & files | `settings.lua:517-518`, rows `:553-566` | 161 | OK |  |
| `chats_dir` | Sessions, Folders & Safety › Folders | Button | Sessions & files | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 162 | OK |  |
| `confirm_policy` | Sessions, Folders & Safety › Safety prompts | Button | Safety › Confirmations | `settings.lua:270-291` rules (web: local only) | 163 | OK |  |
| `confirm_close` | Sessions, Folders & Safety › Safety prompts | Button | Safety › Confirmations | `settings.lua:270-291` rules | 164 | OK |  |
| `rescan` | Sessions, Folders & Safety › Fix-ups | Button | Sessions & files | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 165 | OK |  |
| `refresh_shell_env` | Sessions, Folders & Safety › Fix-ups | Button | Sessions & files | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 166 | OK |  |
| `reload_all_pi` | Sessions, Folders & Safety › Fix-ups | Button | Sessions & files | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 167 | OK |  |
| `restart_all_claude` | Sessions, Folders & Safety › Fix-ups | Button | Sessions & files | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 168 | OK |  |
| `notify_grid` | Notifications | Grid | Notifications | `settings.lua:293-319` grid (Bell toggle, OS and Sound cycles) | 170 | OK |  |
| `bell_dock` | Notifications | Switch | Notifications | `settings.lua:436-439` toggle | 171 | OK |  |
| `agent_notify` | Notifications | Switch | Notifications | `settings.lua:436-439` toggle | 172 | OK |  |
| `pi_status` | Harnesses & Accounts › pi | Status | Harnesses | `settings.lua:486-508` status badges + Checks | 174 | OK |  |
| `pi_ext_guardrails` | Harnesses & Accounts › pi | Switch | Harnesses | `settings.lua:436-439` toggle | 175 | OK |  |
| `pi_ext_shell` | Harnesses & Accounts › pi | Switch | Harnesses | `settings.lua:436-439` toggle | 176 | OK |  |
| `pi_ext_notes` | Harnesses & Accounts › pi | Switch | Harnesses | `settings.lua:436-439` toggle | 177 | OK |  |
| `pi_ext_agents` | Harnesses & Accounts › pi | Switch | Harnesses | `settings.lua:436-439` toggle | 178 | OK |  |
| `pi_ext_model_rules` | Harnesses & Accounts › pi | Switch | Harnesses | `settings.lua:436-439` toggle | 179 | OK |  |
| `pi_ext_memory` | Harnesses & Accounts › pi | Switch | Harnesses | `settings.lua:436-439` toggle | 180 | OK |  |
| `pi_ext_action_items` | Harnesses & Accounts › pi | Switch | Harnesses | `settings.lua:436-439` toggle | 181 | OK |  |
| `pi_default_flags` | Harnesses & Accounts › pi | Button | Harnesses | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 182 | OK | Edits the flags; the palette/menu action does not deep-link here (see action). |
| `claude_status` | Harnesses & Accounts › Claude Code | Status | Harnesses | `settings.lua:486-508` | 183 | OK |  |
| `claude_accounts` | Harnesses & Accounts › Claude Code | List | Harnesses | `settings.lua:321-375` default/rename/remove/add/scan | 184 | OK | Add takes a typed folder path (legacy: native folder picker; still in the palette). |
| `claude_plugins` | Harnesses & Accounts › Claude Code | List | Harnesses | `settings.lua:368-380` read-only list | 185 | OK |  |
| `claude_mcp` | Harnesses & Accounts › Claude Code | List | Harnesses | `settings.lua:368-380` read-only list | 186 | OK |  |
| `claude_skip_permissions` | Harnesses & Accounts › Claude Code | Switch | Harnesses | `settings.lua:436-439` toggle | 187 | OK |  |
| `claude_usage_statusline` | Harnesses & Accounts › Claude Code | Switch | Harnesses | `settings.lua:436-439` toggle | 188 | OK |  |
| `claude_usage_background` | Harnesses & Accounts › Claude Code | Switch | Harnesses | `settings.lua:436-439` toggle | 189 | OK |  |
| `claude_default_flags` | Harnesses & Accounts › Claude Code | Button | Harnesses | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 190 | OK | As pi_default_flags. |
| `codex_status` | Harnesses & Accounts › Codex | Status | Harnesses | `settings.lua:486-508` | 191 | OK |  |
| `codex_accounts` | Harnesses & Accounts › Codex | List | Harnesses | `settings.lua:321-375` | 192 | OK | As claude_accounts. |
| `codex_plugins` | Harnesses & Accounts › Codex | List | Harnesses | `settings.lua:368-380` read-only list | 193 | OK |  |
| `codex_full_access` | Harnesses & Accounts › Codex | Switch | Harnesses | `settings.lua:436-439` toggle | 194 | OK |  |
| `codex_default_flags` | Harnesses & Accounts › Codex | Button | Harnesses | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 195 | OK | As pi_default_flags. |
| `agy_status` | Harnesses & Accounts › Antigravity | Status | Harnesses | `settings.lua:486-508` (+ Install/Update agy) | 196 | OK |  |
| `agy_accounts` | Harnesses & Accounts › Antigravity | List | Harnesses | `settings.lua:321-375` (+ Create profile) | 197 | OK | As claude_accounts. |
| `agy_default_flags` | Harnesses & Accounts › Antigravity | Button | Harnesses | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 198 | OK | As pi_default_flags. |
| `copilot_status` | Harnesses & Accounts › Copilot | Status | Harnesses | `settings.lua:486-508` | 199 | OK |  |
| `copilot_default_flags` | Harnesses & Accounts › Copilot | Button | Harnesses | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 200 | OK | As pi_default_flags. |
| `agent_name` | Atlas & Learning › Identity & Models | Button | Atlas › Identity, models & memory | `settings.lua:463` field + Save | 202 | OK |  |
| `atlas_model` | Atlas & Learning › Identity & Models | Button | Atlas | `settings.lua:382-406` model list (`set_agent_model`) | 203 | OK | Legacy opened pi's selector in Atlas's terminal; that remains on the Inspector Model button. |
| `review_model` | Atlas & Learning › Identity & Models | Button | Atlas › Identity, models & memory | `settings.lua:382-406` field + list + Save (`set_atlas_model`) | 204 | OK |  |
| `investigator_model` | Atlas & Learning › Identity & Models | Button | Atlas › Identity, models & memory | `settings.lua:382-406` field + list + Save | 205 | OK |  |
| `atlas_learns` | Atlas & Learning › Learning switches | Switch | Atlas | `settings.lua:436-439` toggle | 206 | OK |  |
| `prompt_recall_enabled` | Atlas & Learning › Learning switches | Switch | Atlas | `settings.lua:436-439` toggle | 207 | OK |  |
| `memory_cross_project` | Atlas & Learning › Learning switches | Switch | Atlas › Identity, models & memory | `settings.lua:436-439` toggle | 208 | OK |  |
| `dial_mods` | Atlas & Learning › Safety dials | Button | Safety | `settings.lua:457-458` segments | 209 | OK |  |
| `dial_atlas_memory` | Atlas & Learning › Safety dials | Button | Safety | `settings.lua:457-458` segments | 210 | OK |  |
| `dial_atlas_skills` | Atlas & Learning › Safety dials | Button | Safety | `settings.lua:457-458` segments | 211 | OK |  |
| `memory_fts_retention_days` | Atlas & Learning › Retention | Button | Atlas › Identity, models & memory | `settings.lua:465-466` segments | 212 | OK |  |
| `jobs_paused` | Automation & Jobs › Execution | Switch | Job defaults | `settings.lua:436-439` toggle | 214 | OK |  |
| `pi_path` | Automation & Jobs › Execution | Button | Job defaults | `settings.lua:471-473` field + Save (Mac only) | 215 | OK |  |
| `job_limits` | Automation & Jobs › Limits & safety stops | Button | Job defaults | `settings.lua:467-470` 10 fields + Save | 216 | OK |  |
| `jobs` | Automation & Jobs › Execution | Button | Job defaults | `settings.lua:519-521` button (`ACTION_LABELS` `:428`) | 217 | OK |  |
| `mods_enabled` | Extensions & Mods › Lua mods | Switch | Safety › Mods | `settings.lua:436-439` toggle | 219 | OK |  |
| `mod_allow_hide_rows` | Extensions & Mods › Lua mods | Switch | Safety › Mods | `settings.lua:436-439` toggle | 220 | OK |  |
| `remote_machines` | Machines & Web Access | Switch | Machines | `settings.lua:436-439` toggle | 222 | OK |  |
| `machines` | Machines & Web Access | List | Machines | `settings.lua:105-140` Connect/Update/Log in/Open page/Remove/Rename | 223 | OK |  |
| `machine_add` | Machines & Web Access | Button | Machines | `settings.lua:476-481` name + target + Add | 224 | OK |  |
| `web_access` | Machines & Web Access › Web access | Switch | Machines › Web & Phone | `settings.lua:436-439` toggle | 225 | OK |  |
| `web_listen` | Machines & Web Access › Web access | Button | Machines › Web & Phone | `settings.lua:471-473` field + Save (Mac only) | 226 | OK |  |
| `web_pair` | Machines & Web Access › Web access | Button | Machines › Web & Phone | `settings.lua:408-426` Pair a browser + code | 227 | OK |  |
| `web_devices` | Machines & Web Access › Web access | List | Machines › Web & Phone | `settings.lua:142-165` devices + Revoke | 228 | OK |  |
| `machines_reachable` | Machines & Web Access | Switch | Machines | `settings.lua:436-439` toggle | 229 | OK |  |

## 5. Bespoke settings pages (no registry rows)

None of these pages existed on the web in v0.25.0. The web column is therefore "n/a". The new
pages render read-only on web and phone.

| Page | Legacy (v0.25.0) | New location (file:line) | Mac | Gap / fix note |
|---|---|---|---|---|
| **Instructions** | `ui_settings_instructions.odin` / `ui_atlas_instructions.odin`. Global AGENTS.md, a project picker ("Search projects…", the repository's AGENTS.md / CLAUDE.md card), per-harness overrides, effective preview, adoption, an "Adoption backups" link. | Settings › Instructions (`instructions.lua`): shared, per-harness Nothing extra / Add to shared / Replace shared and project files, ordered preview, Copy into…, Write plan files and Undo. Project Tools and Project settings share the compact stack. | PARTIAL | Only the focused project. Restore a backup in Activity & Audit. |
| **Subagents / Crew** | `ui_settings_subagents*.odin`. Filter, harness/project filters, archived list, New, Clone, Reset to default, Archive / Restore / Delete permanently, model / thinking / mode, Open in editor, Adopt, **Adopt all**, "Archive the native file(s)". | Settings › Tool library › Crew (`agent_setup.lua`, `settings_crew.lua`, `tool_editor.lua`): search and filters, assignments, Edit, New, Clone, Reset, Archive, Restore, Delete permanently, model, Copy into Deckhand and Copy all found profiles. | PARTIAL | Single copy leaves the original in place; bulk copy can archive originals. |
| **Skills** | `ui_settings_skills*.odin`. Filter, archived list, New skill, Adopt / Adopt all, Verify & lint, Activate, Trust, **Lock / Unlock, Pin, Sync updated files**, backups Restore, Delete permanently, Open SKILL.md. | Settings › Tool library › Skills (`agent_setup.lua`, `settings_skills.lua`): search, assignments, Edit › Limit, New, Copy into Deckhand, Copy all found skills, Verify, Activate, Protect from agent edits, Trust changed files and backups. | PARTIAL | Pin is not offered. Allow Atlas patches was retired. |
| **Policies & Guardrails** | `ui_settings_policies_mods.odin`, policies half. Filter, New policy, edit **threshold, max per session, shadow mode / days, project / harness / model scope**, Enable / Disable, **Undo this policy's last change**, Refresh, **"Check past sessions for loops"**. | Settings › Safety › Policies & guardrails → `deckhand.settings_policies` (`settings_policies.lua:15-77`): New policy (id, kind, rule, why), Edit… (why only), Enabled toggle. Harness overlays moved to Harnesses › Harness overlays (`settings_overlays.lua`). | PARTIAL | Thresholds, max per session, shadow settings and scopes are kept on save but **cannot be edited** (`settings_policies.lua:15-23`). Missing: Undo, the loop check, a filter. |
| **Mods** (Extensions & Mods list) | `ui_settings_mods.odin`. Filter, Approve, Disable, Revert, Reload, Reload all, Pause / Resume, **Restart without mods**, **Run check**, **View init.lua**, Claim. | Settings › Safety › Mods (`settings.lua:237-265`): Approve / Enable, Disable, Revert, Reload, Pause / Resume mods, Reload all mods. | PARTIAL | Missing: Restart without mods (palette only), Run check, View init.lua, a filter. |
| **This project** (Project) | `SETTINGS_FILE_GROUPS` "project". The project's pi and Claude files. | Settings › Sessions & files › Configuration files: native `settings_files` (`settings.lua:570-625`, `ui_host_bridge.odin:1218-1221`). It lists `.pi`, `.pi/settings.json` and `.claude/settings.json`, with Browse / Open / Create. | OK | Adapted: no section of its own. On the Mac only. |
| **Accounts** (inside Harnesses & Accounts) | Claude Code, Codex and Antigravity accounts: Add… (native folder picker), Make default, Rename, Remove, Scan. | Settings › Harnesses cards (`settings.lua:321-375`): Make default, Rename, Remove… (with confirmation), Add account (typed folder), Scan again, Create profile (agy). | OK | Add takes a typed path. The native picker is still in the palette (`claude_account_add`, `codex_account_add`, `agy_account_add`). |
| **Look** (Appearance) | The Look choice (Graphite, Warm, Ghostty) and View › Look. | Settings › Appearance `look` choice, now with Study 06 (`settings.lua:440-447`); View › Look (`menubar.odin:132-136`). Each look reloads the Lua theme (`ui_host_bridge.odin` `ui_bridge_sync_look`). | OK | — |

## 6. Palette behaviour (⌘K / ⌘P)

| Legacy palette capability (`src/palette.odin` @643a9c1d) | New (`palette.lua`) | Status | Note |
|---|---|---|---|
| Fuzzy search over actions, tabs, sessions and projects (`core.fuzzy_score`, `palette.odin:209`) | Every query word must appear as a plain substring (`palette.lua:26-33`) | PARTIAL | "nsess" no longer finds "New session". Reuse `core.fuzzy_score` or a Lua port of it. |
| Recents, up to `PALETTE_RECENT_MAX`, used to rank | One recent key (`palette.lua:39-44`, `:197`) | PARTIAL | — |
| ⌘P file mode over every project file (`editor_finder.odin`) | At most 500 breadth-first entries (`ui_view.odin:787`, `:901-950`), plus the open documents | PARTIAL | See `open_file`. |
| `@` symbols, `:` line | `palette.lua:47-57` | OK | — |
| Kinds App, Page, Machine, Folder, Flags, Problem (the modes behind `new_app_tab`, `machine_open_page`, `machine_connect` / `remove`, "Add folder on…", the `*_flags` actions, `investigate_problem`) | App: the "New app tab…" row (`palette.lua:81-83`). Flags: the picker. The rest moved to Settings › Machines, the machine menu and Atlas › Insights. | PARTIAL | The palette can no longer list machines or problems. |
| Mod actions | `palette.lua:118-120` | OK | — |
| Web | Quick and Desk rows only (no action table) | n/a | v0.25.0 had no web palette. |

## 7. Added since v0.25.0 (not parity items)

- `look_study06`, `show_fleet`, `edit_ui` and `new_dry_dock`: in the menu (`menubar.odin:59`,
  `:75`, `:118`, `:133`) and the palette.
- Menu leaf items: 118 (114 legacy + these 4).
- `ACTIONS` rows: 237 (250 − 17 removed + 4 added).

## 8. Top gaps, in the order a user would notice them

Each item gives the evidence and the smallest fix that would close it.

1. **The Bridge filter chips do nothing.** The palette actions `quick_running`, `quick_waiting`
   and `quick_pinned` are BROKEN.
   - They toggle core `Set_Filter` flags that no view sends. `src/core/ui_view.odin:154-157`
     sends only view, sort and show_hidden.
   - The visible All / Needs you / Working pills are local Lua state (`sidebar.lua:218-229`,
     `:436-439`), so the menu, the palette and the pills disagree.
   - There is no Pinned-only filter on any client.
   - Web regression: v0.25.0's Running / Waiting / Pinned chips (`web/src/app/Sidebar.tsx:70-72`)
     are gone.
   - Fix: send `only_running`, `only_waiting` and `only_pinned`, filter on them in
     `sidebar.lua` (and in the compact list), and drive the pills through `set_filter`.
2. **The filter field is weaker, and Clear filter is dead.**
   - ⌥⇧⌘F focuses a field that matches only *open* sessions ("Find open sessions",
     `sidebar.lua:389`). Legacy also filtered projects and saved sessions.
   - `clear_filter` is enabled only while the core filter is set, which the field never sets
     (`actions.odin:687-690`), so the row is always greyed (BROKEN).
   - The phone has no filter field at all (`sidebar.lua:411-424`).
   - Fix: back the field with `set_filter{text}`, as legacy did, or retire `clear_filter`.
3. **⌘P / Open file can't find deep files.**
   - `deck.view.files.entries` is capped at 500 entries, breadth first (`ui_view.odin:787`,
     `:901-950`), and matched by plain substrings (`palette.lua:26-33`).
   - The legacy finder fuzzy-ranked every project file (`editor_finder.odin` @643a9c1d).
   - Fix: an on-demand, ranked file query (as `search_project` does) instead of the projected
     tree.
4. **Palette search is substring-only, with one recent.**
   - Legacy used `core.fuzzy_score` and a recents list (`palette.odin:209-232` @643a9c1d).
   - Fix: a fuzzy scorer in `palette.lua` (or one sent from the host) and a short recents list.
5. **"Default flags…", "Atlas learning model…", "Investigator model…", "Add a machine…" and
   "Machines settings…" open Settings on the wrong page.**
   - They only set the focus to "settings" (`actions.odin:170-185`, `:390-404`, `:604-612`).
     The dialog opens on its last-used section (`settings.lua:760`, `:802`, `:820`).
   - Legacy deep-linked into the row's editor.
   - Fix: a `settings_<section>` focus, or a `window.request` with section and highlight that
     `settings.lua` honours (its search jump already takes a `highlight`).
6. **The shortcuts sheet is incomplete.** Settings › Keyboard & Menus lists only menu shortcuts.
   - The 14 `SHORTCUTS_EXTRA` rows are no longer shown: terminal line editing, editor multi-cursor
     and indent, Deck keys, Files ⌘⌫ and F2 (§3).
   - Fix: add them to the window `menus` JSON.
7. **File › New job (`job_new`) doesn't open the job form.**
   - It only switches to the Jobs mode (`actions.odin:461-464`).
   - The Lua `job_sheet` creates a note and tells the user to edit it for model, cost, timeout,
     turns, hours, script and handoff (`job_sheet.lua:55`). The legacy structured form is gone.
   - Fix: open `deckhand.job_sheet` directly and port the schedule, owner, run folder and limits
     fields.
8. **Set up Deckhand lost two of its four steps.**
   - The accounts step (`setup_pick_account`) and the chats-folder step (`setup_pick_chats`) are
     MISSING.
   - The main folder has no native folder picker, only a typed path or a candidate list
     (`setup.lua:108-116`).
   - Fix: add Accounts and Chats folder steps (reusing the Settings controls) and a `pick_folder`
     native button.
9. **Atlas Inbox triage was mouse-only at the audited revision.** Reviewed cards now expose
   `a`, `d`, `x` shortcuts and the three Mac palette actions. The browser uses the same bindings
   only for enabled, bundled buttons; the core currently reserves decisions for the Mac.
10. **`sort_chats` is BROKEN.** Its sort is never sent and `chats.lua` doesn't sort.
    - v0.25.0's web CHATS header had a Sort menu (`Sidebar.tsx:210`).
    - Fix: send `sort[.Chats]` and sort the chats list, or retire the action.
11. **"Dock the agent's drawer" (`pin_agent`) is a dead palette row (BROKEN).**
    - The drawer was deleted. `drawer_pinned` has no reader under `ui/`.
    - GUIDE still documents it.
    - Fix: retire the action and its GUIDE row.
12. **⌥⌘1–⌥⌘6 (`session_1` … `session_6`) don't follow the visible Bridge order.** UNVERIFIED.
    - `session_nth` walks `core.sidebar_open()`. The Bridge orders rows by Pinned, Recent, the
      Lua sort and grouping (`sidebar.lua:138-199`), and shows no numbers.
    - Fix: number the Bridge rows from the same list the shortcut uses.
13. **There is no "What's applied to this tab" view** (`atlas_applied_to_tab`, MISSING).
    - Legacy filtered Atlas and Instructions to the tab's project, harness and model.
    - The nearest substitutes are the Inspector Context tools and the Instructions effective
      layers.
14. **The quick-settings popover is gone.**
    - `quick_settings` and the gear now open the full Settings dialog (`inspector.lua:270`).
      W00 planned a `deck.overlay.quick_settings`.
15. **Policies can't be fully edited.**
    - Threshold, max per session, shadow mode and days, and the project / harness / model scopes
      are kept on save but can't be changed (`settings_policies.lua:15-23`).
    - Undo and "Check past sessions for loops" are missing.
16. **The Mods page lost buttons.** Restart without mods (palette only), Run check, View init.lua
    and a filter are missing (`settings.lua:237-265`).
17. **Skills:** the library now has filters, bulk copy, protection, trust and restore. Pin is still absent.
18. **Instructions covers only the focused project.** The project’s own Tools and Settings
    show the same files. Backups are restored in Activity & Audit.
19. **Crew:** the library now has search and bulk copy with optional archiving. Single copy
    still leaves the original in place.
20. **There is no keyboard or palette route to an open action item** (`answer_action_item`).
    Answers happen only in the Inspector's Action items (`inspector.lua:380`).
21. **"New session on another machine…" has no entry of its own** (`new_session_elsewhere`). It
    works only by picking a remote project in the picker (`picker.lua:353-364`).
22. **"Investigate a problem…" from anywhere is gone.** The palette Problem mode was removed;
    Investigate is now per case in Atlas › Insights (`atlas.lua:199-200`).
23. **The phone Bridge lost filtering.** There is no text filter, no Pinned chip and no Working
    chip. `session_actions.lua:22-33` has All, Needs you, Sort and Hidden only.
24. **Machine actions left the palette.** `machine_connect`, `machine_remove` and
    `machine_open_page` no longer have palette rows, and the palette can no longer list machines.
    The controls are in Settings › Machines and the Bridge machine menu (OK, adapted), but
    keyboard-only users lose the route.
25. **Account and folder adds in Settings take typed paths.** Legacy opened the native folder
    picker. The picker survives only as palette rows (`claude_account_add`, `codex_account_add`,
    `agy_account_add`, `chats_dir`, `home_dir`). Add a "Choose…" button that runs the native
    action, as `main_folder` does (`settings.lua:511-516`).

## 9. Limits of this audit

- **UNVERIFIED at run time.** No app or test was run, so this audit did not check:
  - AppKit menu install, enablement and checkmarks
  - keyboard routing past `menubar_key_action`
  - native bars (editor find and go to line, terminal find, browser bar, agent strip)
  - Lua focus-group keys (the Deck arrows, Esc)
  - whether every command a Lua button sends is accepted for that client (`who`)

  Code paths were followed; behaviour was not observed.
- **The web/phone column is relative to v0.25.0's Preact client**, read from the
  `web/src/app/*.tsx` command calls at 643a9c1d. A "—" means the outcome was not a web feature
  then (W00 §3 GAPs). It does not mean the new web is complete.
- **The Release-Coverage.csv palette (169) and shortcut (124) rows** mirror the GUIDE tables
  (W00). This audit is keyed by action id and menu item, which covers those rows. It does not
  restate them one by one.
