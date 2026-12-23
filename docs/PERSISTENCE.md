# Workspace persistence

What Deckhand saves so the next start restores the workspace: projects, open sessions, tabs,
layout, focus and settings. The core owns all of it: in its own process
(`deckhand-core-serve`) by default, else inside the window's
([How Deckhand runs](GUIDE.md#how-deckhand-runs)). Code: `src/core/persist.odin`; tests:
`src/core/persist_test.odin`, `tests/scripts/restore.sh`.

## Identities

Runtime ids (`project_id`, open session `id`, `tab_id`) are only stable within one run and are not
saved; a restore creates new ones. Saved data uses identities that outlive a run:

| Thing | Saved identity |
|---|---|
| project | `cwd` (absolute path) |
| session | pi's session id (UUID) + `cwd` + `session_dir` (`""` = pi's default store) |
| tab | position in its session + kind (+ kind-specific fields) |

Not the session file path: it encodes cwd and timestamps, and a session may live in its own
`--session-dir` (Home does).
Deckhand picks the UUID for new chats (`pi --session-id <uuid>`). On restore the session file is
looked up by UUID (in `session_dir`, else the project's folder in pi's store) and pi resumes it with
`pi --session <file>` in `cwd` (plus `--session-dir` when set). A session whose file or cwd is gone
is restored marked `missing` ("gone"): never started, never recreated empty.

## File

`<data dir>/workspace.json`. The data dir is `~/Library/Application Support/Deckhand` (Linux:
`$XDG_DATA_HOME/deckhand`, default `~/.local/share/deckhand`). On macOS the rename's data dir move
(`data_dir_migrate`) renames an install's `…/pi-desk` to `…/Deckhand` at a core's start, with a
link back (Linux keeps an existing `…/pi-desk`); `DECKHAND_DATA_DIR` overrides both
(`data_dir` in `src/core/platform.odin`). The file is mode `0600`, written whole and atomically
(temp file in the same dir, fsync, rename) one second after the first change to saved data (pi
status, panel, focus and tab-exit updates do not count), only when the content changed, and once
more when the core exits (a Quit, Stop All, SIGTERM at logout or a handover, the idle exit).
Test mode saves and restores only with an explicit `DECKHAND_DATA_DIR`.

```json
{"v":1,
"projects":[{"cwd":"/Users/me/w/app","name":"App"},{"cwd":"/Users/me/w/new"}],"selected_project":"/Users/me/w/app",
"open_sessions":[{"pi_session_id":"7df238b2-fd48-4586-9110-35ea73669d4d","cwd":"/Users/me/w/app","session_dir":"","project":"/Users/me/w/app","tabs":[{"kind":"pi"},{"kind":"shell","title":"shell 1","cwd":"/Users/me/w/app/src"}],"active_tab":1}],"current_session":0,
"home":{"pi_session_id":"0c41e9a2-5d0e-4b8e-9b7a-2f1c3d4e5f60"},
"layout":{"left_width":300,"right_width":320,"left_open":true,"right_open":true,"panels":[],"collapsed":["shells"],"left_tab":"files"},
"files":{"expanded":[{"root":"/Users/me/w/app","dirs":["src","src/ui"]}]},
"sidebar":{"pinned_projects":["/Users/me/w/app"],"pinned_sessions":["7df238b2-…"],"hidden_projects":["/Users/me/w/old"],"sort":{"projects":"name"},"folded":{"chats":true},"show_hidden":true},
"settings":{"confirm":{"control":{"tab_close":"trusted"}},"confirm_close":{"shell":"always"},"theme":"ghostty","reduce_motion":true,"appearance":"light","text_size":"large"}}
```

- `projects`: projects added by hand, renamed, selected, or holding a saved session. Projects
  derived from pi's store are found again by scanning; saved entries add names and bring back
  hand-added projects (on top, in saved order). A project whose folder is gone shows as missing.
- `open_sessions`: sessions restored from the file are always kept, even while gone (a volume may
  come back); sessions opened this run are saved once their session file exists (a new chat pi has
  not written yet is left out), or before that while a shell, Claude or Codex tab beside the pi tab
  runs or waits to start (a machine without pi: its pi tab exited 127 and the user works in a
  shell there). Such a session is saved with `"no_file": true`: restored not gone (its held tabs
  are adopted, its pi tab tries pi again when shown, `pi --session-id`), and saved again only by
  the same rule, so once its last live tab ends it is dropped. When pi writes the file after all,
  the workspace is saved again at the end of that turn, without the key. An older Deckhand ignores the key
  and restores it gone. File lookups are cached: a found file costs a stat, a missing one a
  stat of its dir until that dir changes. `tabs[0]` is the pi tab (a Claude-only session's: its Claude tab, below); shell tabs save
  their title and the live shell's cwd (read from the process; the start dir if unknown).
  Editor tabs save their file's `path` (diff views are not saved; unsaved edits are not kept:
  the tab reopens the file as it is on disk). Browser tabs save `url` and `title`
  (`{"kind":"browser","url":…,"title":…}`; not the back/forward list): they come back in their
  own session and load once shown (docs/BROWSER.md §2.4). A tab a mod's card opened (`mod_open`)
  also saves `opened_by_mod` and `opened_by_name`, the label it keeps (**Opened by mod _name_**). A user name and password in the
  URL (`user:pw@`) are never saved (nor shown in State); the query string and fragment are kept as
  they are, and may hold sign-in tokens (an OAuth `code` or `access_token`). Unknown tab kinds are skipped on restore.
  Claude tabs save `{"kind":"claude","claude_session_id"?,"cwd","args"?,"account"?}` (docs/CLAUDE-TABS.md): Claude
  Code's session id once its SessionStart hook reported it, where it ran, the user's extra
  flags, and `account`: its account's config folder (§1b; it starts there again; absent: the default). A saved id that is not a session id, or flags Deckhand sets itself, drop the tab.
  Codex tabs save the same fields with `"kind":"codex"` (`account`: its Codex home; docs/CODEX.md)
  and restore with `codex resume <id>`; an older Deckhand skips the unknown kind rather than start
  Claude Code on a Codex id.
- **Panes** (docs/GUIDE.md, split panes): a session split into panes also saves `panes`; a
  session with one pane has no `panes` key:

  ```json
  {"pi_session_id":"…","tabs":[{"kind":"pi"},{"kind":"shell",…},{"kind":"shell",…},{"kind":"shell",…}],"active_tab":1,
   "panes":{"tree":{"split":"right","ratio":0.347,"a":{"pane":0},
                    "b":{"split":"down","ratio":0.500,"a":{"pane":1},"b":{"pane":2}}},
            "tab_pane":[1,0,1,2],"active":[1,0,3],"focused":0}}
  ```

  `tree` is the layout: a pane `{"pane":N}` or a split `{"split":"right"|"down","ratio","a","b"}`
  (`right`: `a` left of `b`; `down`: `a` above `b`; `ratio`: `a`'s share, 3 decimals). Panes are
  numbered in the tree's order (left to right, top to bottom). `tab_pane[j]` is the pane of the
  saved tab `j` (the pi tab, `tabs[0]`, may be in any pane), `active[N]` the saved tab pane `N`
  shows, `focused` the pane with the keyboard; `active_tab` stays the focused pane's shown tab.
  An IDE with open files saves `ide_panes` in the same format, even with one leaf so it
  remembers the active file. Both layouts index the same `tabs` array. Membership comes from
  the tab kind, not the saved layout: editors (and Changes) are IDE tabs; a Markdown tab is a
  Session tab unless it says `"ide":true` (the user opened it in the IDE; its place is in
  `ide_panes`); Atlas (`home`) has no IDE, so it never saves `ide_panes` or the flag. A Markdown
  tab without the flag, or an Atlas tab, that an older Deckhand saved in `ide_panes` comes back
  in the Session set, in its `panes` place (the first pane), not shown. When `ide_panes` is absent, the old `panes` tree is
  restored independently for Session and IDE, pruning each side's empty leaves.
  Pane ids, sizes, the focus history and drags are not saved.
  Restored with `restore_session` (`persist.odin` `panes_parse`, `panes_restore.odin`). The tabs
  always come back from `tabs`; `panes` only places them, and a layout that does not fit never
  fails the restore. A malformed tree, a single pane or more than 8 panes give one pane. A
  `ratio` is clamped into 0.05–0.95. A tab with no valid `tab_pane` goes to the focused pane (a
  bad `focused`: the first pane). A pane shows its `active` tab, else the saved `active_tab` if it
  is there, else its first tab. A pane none of whose tabs came back (app tabs, diff views and the
  other tabs every restore drops) is removed and the split around it closes.
- A session a job run opened (docs/ATLAS.md §3.7) also has `"origin_job"` (the job's id) and
  `"origin_run"` (its run's folder name), so the sidebar still says "from job X" after a restart.
  An older Deckhand ignores them; an `origin_job` that is not a job id is dropped on restore.
- A project's Files session (no agent, file tabs only; `src/core/files_session.odin`) is not in
  `open_sessions` but in its own key, `"files_sessions":[{"project","tabs":[{"kind":"editor"|"markdown","path"}],"active_tab","ide_panes"?,"current"?}]`,
  so an older Deckhand ignores it and keeps the rest. On restore a project no longer listed is
  skipped, and each file must still pass the open rules (a regular file, not a sign-in, inside the
  project or the checkout its Files tree shows); one with no file left does not come back.
  Standalone IDE folders use the same tabs and split layout in `files.folder_sessions`, keyed
  by `folder` instead of `project`. Only the 12 entries in `files.recent_folders` qualify,
  with up to 64 tabs each. A missing folder keeps its layout until reconnected; its files
  are checked again before reopening. Removing the entry also forgets its expanded folders.
- A Claude-only session (docs/CLAUDE-TABS.md §1) is saved in `open_sessions` as
  `{"agent":"claude","claude_session_id","pi_session_id":"","cwd","project","tabs":[{"kind":"claude",…},…],"active_tab"}`:
  `tabs[0]` is its main Claude tab (same id; a Codex-only session's is `"kind":"codex"`), never a
  pi tab; saved once Claude (or Codex) reported its session id; `pi_session_id` is `""`. Known
  limit: one whose program exits before it reports an id is not saved. Restored with `restore_session` and `agent: claude`; a
  saved id that is not a session id, or a first tab that is not that Claude tab, drops the
  session. No `agent`: a pi session.
- `claude_sessions`: `[{id, cwd, project, title?, used, args?, named?, transcript?, model?, account}]`, most recent first, at most 100:
  the Claude sessions Deckhand ran, the Claude rows of each project's session list. `title` is the
  first prompt's first line or the user's rename (≤ 80 characters); `used` the last prompt (or
  close). `named: true` when `title` is the user's rename (pushed to Claude
  Code as its session title, docs/CLAUDE-TABS.md §4b). `transcript`: Claude Code's transcript file as
  SessionStart reported it, kept only under Claude's config dir's `projects/` (checked again on
  load: one that is not is dropped); never read. `model`: the last model reported (SessionStart,
  PostModelSwitch). `account`: the config folder it ran under (written at each start; left out
  for an older entry, which means the default account as resolved when it is used, never stamped
  at load). `transcript` may be under any account's `projects/`. `codex: true` marks a Codex
  conversation (its `account` a Codex home). Restored with
  `claude_restore_history` (internal).
- `usage`: the USAGE section's last reads (`src/core/usage.odin`; docs/GUIDE.md "Usage"):
  `[{key, source, home, label, plan, status, credits, limit_hit, read_at, account_hash,
  windows: [{name, used_percent, window_mins, resets_at}]}]`, at most 32, only accounts read at
  least once: numbers, labels and times (Unix seconds), so a restart shows them with their age.
  `account_hash` is an HMAC-SHA256 prefix of Codex's account id under this install's own random
  key (two homes on one account share a row), never the id; the key is `usage-salt` in the data
  dir (32 random bytes, 0600, made on first use, never in `workspace.json`). A hash saved before
  the key existed (a fixed one) matches no new one: those homes stop sharing a row until both
  are read again. Only accounts still configured are saved. Restored as it is: Codex entries with
  an absolute home whose `key` is `codex:<home>` and a status of `ok`, `no_limits` or
  `signed_out`; percents at most 100, -1 (not known) for one below 0 or missing; at most 8
  windows; a `read_at` in the future comes back as now. The next automatic read is due 5 minutes
  after `read_at`.
- `current_session` and `active_tab` are positions in the saved lists (left out if none). While
  the Deck view shows no session (`show_no_session`), `current_session` is the session that was
  current before it (`shown_before`), so a relaunch shows that one.
  When that session is another machine's, `current_machine_session` holds its id as this Mac shows
  it (`m<machine no>:<id>`) instead: once that machine's link brings its sessions back, it is shown
  again, unless the user chose a session, the Deck view, Settings or a project since launch
  (`persist_machine_merged`, `persist_user_chose`).
- Other machines' projects and open sessions (Machines over SSH) are never saved here: each
  machine saves its own (only the id of the one on screen, `current_machine_session` above).
  `selected_project` is saved only when it is this Mac's.
- `home`: `{"pi_session_id", "model_applied"?}` of the Home session, once it was opened. Its
  session dir (`<data dir>/home`) and cwd (the main folder when set and reachable, else
  `<data dir>/home`; never `~`, for macOS privacy prompts; looked up at each start) are
  Deckhand's own and not saved. `fork_from`: Atlas's old session file while a fork into the
  main folder is pending. When the old session's header records another cwd, Atlas starts with
  `pi --fork <old file> --session-id <id>` (`home_fork_id`: the same id for every attempt at the
  same move); once that file exists `fork_from` goes, and if pi exits without writing it the old
  session is resumed instead. The old file is never touched (`home_session_start`,
  `home_fork_exited` in `src/core/home.odin`). Restored not started; the first open of the
  agent's drawer resumes it (`pi --session-dir <data dir>/home --session <file>`, or
  `--session-id <id>` if pi never wrote
  it). `model_applied` is the `agent_model` it last ran with (recorded at pi's first status): `--model` is passed again only
  when the setting differs (docs/PROTOCOL.md §8). Home is not in `open_sessions`. Its prompt
  file `<data dir>/atlas/ATLAS.md` is the user's and never rewritten.
- `layout.drawer_width`, `layout.drawer_pinned`, `layout.drawer_open`: the agent's drawer. Open
  when saved = it opens (and the agent starts) at the next start.
- `layout.left_tab`: `"files"` while the left column shows the Files tab (left out for Sessions).
- `files.expanded`: the Files tab's open folders per tree root (a project or session folder, real
  path), most recently used first, relative to the root; at most 32 roots and 256 folders each.
  Restored with `files_expand` (folders that are gone are dropped). The filter is not saved.
- `files.checkouts`: `[{"base", "path"}]`, the checkout (a git worktree or the main checkout) a
  project's or session's Files tree shows instead of its own folder; restored first with
  `files_set_root` (dropped when the folder is gone or not a checkout of the same repository).
- An open session running in a worktree of its project (`worktree_session`) saves its `cwd`;
  `restore_session` starts it there again while that folder is still a checkout of the project's
  repository (else in the project's folder).
- `settings.agent_name`, `settings.agent_model` (when set), `settings.notify: false` and
  `settings.tidy_projects: false` (when off), `settings.keep_sessions` (only once you changed it;
  absent: the default, on; the session holder's `tokens.json` is its own file, above),
  `settings.separate_core` (only when it differs from the default, on: read by the window at
  launch, to run the core in its own process or not), `settings.remote_machines` and
  `settings.machines_reachable` (Machines over SSH, Allow other machines to connect: only when
  they differ from the defaults, on and off), `settings.dim_panes: false` (when off), and
  `settings.bell` (the gear's *Notify me about* grid, `set_notifications`; only once something
  differs from the defaults): `finished`, `waiting`, `errors`, `jobs` (`false`: the bell does not
  collect it), `macos` and `sound` (`{"<group>": …}`, only groups not at their default), `dock:
  false`, and `os: false` while every group's macOS notification is never (what an older build
  reads). A 0.27.0 file's `settings.prompt_rail`, `settings.pi_inline`,
  `settings.codex_inline` and `settings.claude_inline` (the prompt rail and Inline mode, removed
  in 0.27.1) are ignored and left out of the next save. A file from before per-group settings (`os` and the four groups, no `macos`) gives a
  group the bell did not collect `never` and no sound. The tidy list's state (temp, missing, nesting) is
  derived at each scan and not saved. A project added by hand is saved in `projects` with
  `"added": true`, so a subfolder you added stays a top-level row across restarts (as pinned
  ones do); restored as saved (`added` absent: a found row that nests), never selected one by
  one. A folder only Claude Code ran in (docs/CLAUDE-TABS.md §4c) is saved with `"claude": true`: the
  Rescan after launch keeps it while an account still has its transcripts, else drops it
  (unless added, named or open). `sidebar.expanded`: the Projects tree's parent and group rows you opened, by folder
  path (collapsed by default; restored with `set_row_expanded`).
- `close_session` removes a session from the open sessions, so the next save drops it.
- Chats: the Chats entry is not in `projects` (it is always there when Deckhand has a data dir).
  An open chat is saved like any session plus `"chat": true` (`cwd` = the Chats folder, pi's
  normal store) and goes back into Chats while chats still run in that folder; a chat from an
  earlier Chats folder (the chats folder changed) goes back into that folder's project.
  An older file's `settings.chats_readonly`, tabs' and `claude_sessions` entries' `readonly` and
  top-level `claude_readonly_ids` (the removed Start chats read-only) are ignored: such a tab
  starts as a full agent.
- Agent memory (`settings.atlas_learns`) defaults to off. An older `learning_paused: true`
  turns it off even if it was enabled. The next save omits the pause and obsolete review,
  investigation and learning-model preferences.
- Claude Code accounts (`src/core/claude_accounts.odin`, docs/CLAUDE-TABS.md §1b): `settings.claude_accounts`
  (`[{dir, label?, added?, removed?}]`: only what the user changed: a name of their own, a folder
  they added, one they removed; absolute folders, at most 64), `settings.claude_account_default`
  (the chosen default's folder; left out: the environment's) and `settings.claude_account_last`
  (the account a Claude session last started with). Folders and names only, never a secret or a
  file's content. Restored in place (no command); found folders are looked for again at start.
- Folders (`src/core/folders.odin`): `settings.home_dir` (the main folder), `settings.folders`
  (`{"chats": "/abs", …}`: only overridden subfolders) and `settings.setup_seen: true` (the
  first-run sheet was done or skipped), each when set. Restored with `set_folder` (overrides
  first), then `set_home_dir` as the internal caller: nothing is made at restore, and a main
  folder that is not there (an unplugged drive) stays set. Old keys are read once: `notes_dir`
  becomes `home_dir`; `chats_dir` becomes the chats override unless it is `<home_dir>/chats`
  (with a `notes_dir` but no `chats_dir`, `~/Chats` becomes the override). Nothing is ever moved
  between folders.
- `sidebar`: only what differs from the defaults. Pins (in pinned order) and hidden items by
  identity (project cwd with symlinks resolved, pi session id or a Claude row's Claude session id), so they survive rescans; project
  entries whose folder no longer exists are dropped at save;
  the sort per section (`projects`, `sessions`, `chats`; default `recent`), folded sections
  (`open`, `projects`, `chats`, `this_mac`: this Mac's header while Machines over SSH is on, and
  `usage`: the USAGE section, folded to one line per account),
  `view` (`attention`: the Sessions column's Attention view; default `projects`, not written) and
  `show_hidden`. The filter text and quick filters are not saved. Restored with the internal
  `restore_sidebar`, then `set_sort`, `set_sidebar_folded`, `set_sidebar_view`, `set_filter`.
- `settings`: only non-default values. `confirm`/`confirm_close` are user-only settings; reading
  them back from the user's own file is the user setting them. Besides those above:
  `theme`, `reduce_motion`, `appearance`, `text_size`, `terminal_text_size`;
  `claude_skip_permissions` and `codex_full_access` (`set_claude_default_flags`), `pi_extensions`
  (`{name: on}`, `set_pi_extension`), `last_harness` (the New session picker's first row);
  `codex_accounts`, `codex_account_default`, `codex_account_last` (as the Claude keys); for
  Atlas's jobs `pi_path`, `jobs_path` (the PATH runs get, read once from the login shell),
  `jobs_paused` and `job_limits`. The four settings only this Mac's user
  may change (`set_machines_reachable`, `set_remote_machines`, `set_pi_extension`,
  `set_claude_default_flags`; PROTOCOL.md §2) are restored from this file like the rest: the file
  is the user's own. Update checks and the update's progress are in `<data dir>/update.json`, not
  here.
- Focus always comes back to the terminal (a text field's content is not saved).
- Not saved: runtime ids, `version`, the session list (rescanned), pending confirmations and their
  tokens, socket tokens, pi status and blockers, panel contents, the command log, text-field
  contents, terminal scrollback, a zoomed pane (`zoom_pane`), which tabs were seen
  (`set_unread`, `mark_all_read`), the bell's entries, and the window's list of closed tabs for
  **Reopen Closed Tab** (⇧⌘T: in the window's memory only, `window/src/app.rs`).

## Kept sessions

With `keep_sessions` on (the default), the session holder keeps the tabs' processes running
across core restarts and updates (on Linux too, where the holder runs in a systemd scope of its
own; an orphan an upgrade's keeper adopts ends with an unknown exit code there). These let the next core take them back:

- **`<data dir>/tokens.json`**: the socket tokens of the tabs whose process runs in the holder, so
  those processes can reconnect to the next core (PROTOCOL.md §2). Keyed by holder terminal,
  sha256 hashes only, never a token. Per terminal it also says what was started there (`kind`:
  shell, pi, claude or codex; for pi its optional extensions `extras`, its integration's content
stamp `integration`, where it loads the integration from `origin` (`link`: `<data dir>/core/current`;
`version`: an installed version's own folder; `other`; absent: written by an older core) and that
version's `build` (its sha12) and `names`, a digest of its `-e` list; for a shell `command`,
  a Log in… tab's ssh): a restored tab of another kind never adopts that terminal. An older file's `pi_ro` and `ro` are ignored. A challenge-only reconnect token says `"hello":"challenge"`; its hash is the challenge
  hello's key (PROTOCOL.md §2). Written whenever a holder is attached, rewritten atomically on
  every mint and revoke, MAC'd with the holder's in-memory key (`src/core/macfile.odin`: a
  `deckhand-mac 1 tokens <hmac>` line, then the JSON). A file that does not verify is ignored
  whole. A new holder (no terminals) removes the old file; entries for terminals the holder no
  longer lists are dropped at start.
- **`workspace.json`'s `held` ids.** A terminal tab (pi, shell, Claude, Home's pi) whose process
  runs in the holder saves `"held": <terminal id>`, and the file has a top-level `"holder": <its instance id>`: held ids are
  adopted only from that same holder.
- **`<data dir>/handover.json` and `<data dir>/handover/<id>.snap`**, written when the core stops
  and hands its sessions to the holder or to a new core (`src/core/holder_adopt.odin`,
  `src/core/core_handover.odin`). Each snapshot (`0600`) is a terminal's screen at the offset the
  holder acked (`src/core/snapshot.odin`). `handover.json` is MAC'd as `handover`:
  `{"v":1,"min_reader":1,"holder":<WELCOME instance>,"written":<unix>,
  "terminals":[{"term","offset","sha256","format","inexact"}]}`. Both are read once by the next
  core and removed. They are used only when the MAC verifies, `min_reader` ≤ 1, `holder` is the
  attached holder's instance (random per holder run, so also this boot) and the holder says the
  last core said goodbye (`trust.handover_fresh`); each snapshot only when its sha256 matches.
  Otherwise the terminals are rebuilt from the holder's tails (`inexact`). If the handover can't
  be written (disk full, an unwritable data dir), nothing is sent to the holder: the sessions run
  on and the next core rebuilds them from the tails.

Other files of the core and the window:

- `<data dir>/window-floor`: one `X.Y.Z` line, the newest window version that attached, so a core
  that starts again still refuses an older window (PROTOCOL.md §5a).
- `<data dir>/background-core-noticed`: a marker (one line, `shown`), written by the window as it
  closes after the first close's notice (the sessions run on) was answered with Close Window or a
  second ⌘Q. Until it exists, a close over a background core shows that notice first.
- `<data dir>/machines.json` (`0600`): the machines added in Settings › Machines
  (`src/core/machines.odin`): `{"next": N, "machines": [{no, name, target, os, arch, core_path,
  via?}]}`; numbers come from `next` and are never reused. Written atomically when a machine is
  added, removed or renamed, and when its link first learns its OS. A file that cannot be read gives no machines, and adding
  one is refused until it is fixed or removed. Their status, version and linger are not saved:
  each link finds them again.
- Legacy `loop/`, investigation artifacts and `metrics/review-budget.json` are ignored, not deleted.
- `<data dir>/machine-install/`: temporary downloads of an install or update on another machine
  (`machine_install`), removed when it ends and at the next start.
- `<data dir>/core/`: the installed copies of Deckhand Core.app, `current` and `previous`, and
  `use-previous` while the user chose **Use previous core**
  ([background-core.md](plans/background-core.md) §7.1).

## Services

Services (GUIDE.md "Services", `src/core/services_run.odin`) keep their own files, never
`workspace.json` and never `tokens.json` (a released core refuses that whole file on a kind it does
not know; `tests/persist/tokens-released.json` pins its format):

- **`<data dir>/services.json`** (0600, written atomically, grow-only: what a core does not know
  it writes back as it was: top-level keys, an entry's unknown keys, and whole entries it cannot
  run, such as another kind's id or a spec with a later key): `{"v":1,"services":[…]}`, one entry
  per service: `id` (`u/<slug>`), `owner` (`user`), `created_by`, `hash` (the approved SHA-256),
  `argv0` (the program the save resolved), `approved_at`, `stopped_by_user`, `restarts`,
  `last_exit` (`{code, signal}`), `toml` (the approved text: its name, ports, health and open hold
  while a changed file waits for review), and while one runs `instance`: `{holder_instance,
  terminal, pid, pgid, start_time, hash, started_at}`, written as soon as it is spawned; while
  the last instance may still run, `previous` (the same). An older core's keys (`holder_pid`,
  `holder_start`, `boot`, `seen_at`, `exit_mark`) are ignored. The next core claims `instance` only when the attached holder is that
  `holder_instance` and lists `terminal` with that `pid`, whose start time is `start_time`;
  otherwise it is away (its holder may still run) or its group is cleaned up. An entry whose
  `toml` and `argv0` no longer hash to `hash` is dropped.
- **`<data dir>/services/<slug>/run.lock`** (0600, empty): the run lock. `svc-run` takes it
  (`flock`) before the program starts and keeps it at fd 100, and the program and its children
  inherit it: besides the leader (the recorded pid and start time) and its group, any process that
  holds the lock at fd 100 is the service's (in its group or out of it; one that only opened the
  file, as `tail -f` would, is not), and the service may still run (no new start) while the
  lock is held.
  A reboot frees it.
- **`<data dir>/services/<slug>/service.toml`** (0600 folder): the spec as saved. Edited outside
  Deckhand, it no longer matches the approved hash: changed: review.
- **`<data dir>/services/<slug>/logs/current.log`** (0600), with `current.log.1` and `.2`: the
  program's output, appended (`O_APPEND`), turned over by copy and truncate at 10 MiB (`.1` gets
  the last 10 MiB).

## Atlas and mod files in the data directory

Files used by memory and customizations ([ATLAS.md §6a](ATLAS.md#6a-memory-and-customizations))
and the supervised mod host ([DEVELOPING.md](DEVELOPING.md#processes)):

- `<data dir>/ledger.json` (`0600` atomic JSON; a corrupt file moves aside to
  `ledger.json.bad-<unix>`) and `<data dir>/ledger-backups/` (`.bak` snapshots for one-click undo;
  `src/core/ledger.odin`).
- `<data dir>/memory-index.db` (`0600` WAL SQLite FTS5 search cache, fully rebuildable from source
  files) and `<data dir>/memory-metrics.jsonl` (`0600`, rotated; `src/core/memory_index.odin`).
  Near-duplicate detection (`src/core/semantic_dedup.odin`) runs purely in memory (char 3-gram
  cosine + stemmed token Jaccard with a strict negation/polarity guard and an optional
  `Semantic_Embedder_Proc` callback seam for future local embeddings—no extra files or external
  runtimes).
- `<data dir>/metrics/skill-usage.jsonl` (append-only skill usage log,
  no prompt text) and `<data dir>/metrics/skill-stats.json` (skill usage counters;
  `src/core/skills.odin`). Retired legacy files on disk (`instruction-rules.json`,
  `curator-state.json`, `memory-exposures.jsonl`, `exposure-summary.jsonl`,
  `native-memory-evidence.json`, `review-quality.json`, `weekly-learned.json`,
  `<data dir>/jobs/atlas-review/runs/`, and `<notes root>/prompts/review.md`) are ignored and
  never deleted.
- `<data dir>/harness-skills/{pi,claude,codex}/<slug>/SKILL.md`: symlink-safe mirror of active
  shared skills (`src/core/skills.odin`).
- `<data dir>/mod-state.json` (mod registry, approvals, blame counts, metrics) and
  `<data dir>/mods/<mod_id>/` (`mod.toml`, `worker/main.js` and `ui/`; `src/core/mod_host.odin`).
- `<data dir>/harness-overlays.json` (`0600` atomic JSON store of user and mod harness-rule
  overlays; `src/core/harness_overlay.odin`).
- `<data dir>/grants.json` (`0600` atomic JSON, never through a symlink, at most 16 MiB) and
  `<data dir>/grant-bases/<group>/` (`0700`, files `0600`): agent access and its history groups
  (`src/core/delegation.odin`; [PROTOCOL.md](PROTOCOL.md) `grant_create`). The core is its only
  writer: as it loads the file (a background core as it starts) it migrates the legacy Safety
  Dial once, ends the `session` grants and open history groups of an earlier launch, and saves.
  A window attached to a background core only reads it: it migrates, ends, saves and removes
  nothing (not even a stale temp file), and shows each grant as the core saved it. Both read the
  file again when its `lstat` signature (device, inode, size, modification time) is not the one
  they last loaded or saved, and otherwise read nothing: so an edit outside Deckhand, or an
  unreadable file fixed or removed, reaches the core and the window alike without a restart.

## Restore

When the core starts, after the store scan and before `deckhand DIR`, the file is replayed as
ordinary commands with caller `internal` (so they appear in the command log): `set_theme`,
`set_reduce_motion`, `set_dim_panes`, `set_appearance`, `set_text_size`, `set_terminal_text_size`,
`set_notifications`, `set_confirm_policy`, `set_close_confirm`, `add_project` (projects the scan did not find),
`rename_project`, `restore_session` (internal only: an open session with its tabs `not_started`;
with `"home": true` the Home session), `set_panel`, `set_panel_collapsed`, `set_left_tab`,
`set_layout`, `files_expand`, `restore_sidebar` (internal only), `set_sort`,
`set_sidebar_folded`, `set_sidebar_view`, `set_filter` (`show_hidden`), `select_project`, and
the settings' own commands (`set_claude_default_flags`, `set_pi_extension`, `set_agent_name`,
`set_agent_model`, `set_notify`, `set_tidy_projects`, `set_keep_sessions`, `set_folder`,
`set_home_dir`, `set_pi_path`, `set_job_limits`, `jobs_pause`).

- **Held tabs first.** Tabs with a `held` id the session holder still lists are adopted at once
  (not lazily): the terminal comes back from the handover snapshot plus the holder's tail
  (exact), or from the tail alone (`inexact` in State), and the tab is `running`. Replies to
  queries in the replayed bytes are dropped. A held terminal no tab claims is hung up only when
  nothing can be lost: it already ended, or the file restored cleanly, was saved with this holder
  and listed it. Otherwise (`--fresh`, a file moved aside, a crash before the first save, another
  holder's ids) it keeps running unseen, and a toast says how many ("N kept sessions weren't
  restored"); **Quit Deckhand and Stop All Sessions…** ends them. A `held` id the holder no longer
  lists restores as below.
- **Then the current session.** The core focuses the saved current tab (`persist_after_layout`),
  which starts that session; every other session starts when it is focused (lazy restore).
  `deckhand DIR` opening a new chat skips this.
- Shell tabs restart as a new login shell in their saved cwd (the session's if that is gone) and
  print a dim note that the old history is not kept. Claude tabs start `claude --plugin-dir …
  --resume <id> <flags>` in their saved cwd (no `--resume` when no id was reported), with a new
  token; with Claude Code not installed they say why and show as exited (docs/CLAUDE-TABS.md §1).
- Corrupt file, unknown `v`, not a regular file, or over 4 MB (checked before reading) → moved
  aside to `workspace.json.bad-<unix time>`, start empty. Nothing is changed before the file is
  validated.
- `deckhand --fresh` → no restore; an existing file is moved aside to
  `workspace.json.bak-<unix time>` and the new run saves normally.
- Restore time is logged to stderr (`workspace restored … in N ms`, `restored session started N ms
  after launch`).
