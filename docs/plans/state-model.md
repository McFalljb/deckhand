# The control plane reads a snapshot, not the disk (#635)

Status (2026-12-18): **design, revision 3**. It replaces revision 2, a larger plan (an index, a
worker pool, projections and seven new `State` fields) that the user turned down as
overcomplicated: "we are not consuming 100s of thousands of files its only a couple that we already
know about". Every `file:line` is at `origin/main` 8c5bbee2, relative to `src/`.

## The problem

The window freezes for 7–62 s on a session switch (#635). The control plane's **gather**
(`core/ui_control_plane.odin`: `ui_control_plane_gather`, `ui_control_plane_gather_settings`,
`ui_control_plane_gather_atlas`) reads the disk on the UI thread: `ui_window_view` in the window
(`ui_host_bridge.odin:554`), and `ui_supervisor_cp` in the core (`core/ui_supervisor.odin:578`). A
scanner that holds `open(2)` (Microsoft Defender's EndpointSecurity client in the report) holds the
frame for every file the gather opens.

The gather reads a known, small set of files: the focused project's instruction files, its
`.github` folder, the shared instructions, the harnesses' config folders, the stores in the data
folder. The frame-I/O counter (#637, `core/frame_io.odin`) measures it. On a project switch, in the
unit test's two-project fixture (`frame_io_baseline_project_switch`):

| part | filesystem calls on a switch |
|---|---:|
| instructions | 219 |
| catalog | 46 |
| harnesses, grants, worktrees | 17 |
| a switch with the new project 10 ms slow per call | 900 ms (88 waits) |

## The design

**One snapshot thread per gathering process** (the core, and the window when it gathers itself).
It keeps a snapshot of exactly the (operation, path) pairs the gather asked for, nothing else.
Every ~2 s, or at once when woken, it makes a **pass**:

- `stat`, `lstat` and `realpath` entries are done again (they are as cheap as the signature);
- read and list entries are read or listed again only when their signature (a `stat`, or an
  `lstat` for an `O_NOFOLLOW` read: device, inode, size, mtime, mode) moved.

It publishes the result as an **immutable snapshot** through one locked slot (a reference count:
the gather holds the one it started with until it ends).

**Recording.** In a gather, each converted file call looks its (operation, path) up in the
snapshot and records it. At the end the gather hands the set it asked for to the thread, which
adds the new pairs and keeps them fresh. A pair nobody asked for in 10 minutes is dropped.

**The gather's logic stays as it is.** The helpers it calls (`path_stat`, `fs_real_resolve`,
`memory_is_symlink_path`, the bounded reads, the directory lists) branch once at the system call:
in a converted part of a supervisor gather they read the snapshot; anywhere else (commands, writes,
launches, every other caller) they call the OS as today. The operation is part of the key: `lstat`,
`stat`, `realpath`, an `O_NOFOLLOW` read and a following read are separate entries, so each safety
check sees exactly what its system call would return. A read entry keeps what the open file
showed: `open`'s errno, `fstat`, the real path (`F_GETPATH`), and the bytes.

**A miss is never "absent".** A pair not in the snapshot yet marks the gather **incomplete**: its
result is thrown away and the **last complete result stays** (two arenas). The pair is queued and
the thread woken; the next pass fills it, and the gather runs again once a newer snapshot is out.
On a first view or a switch to an unseen project the gather converges in a few passes of a few
milliseconds each; meanwhile the window shows the last result instead of freezing.

**The gate.** A successful command that changes a store already calls
`ui_control_plane_bump({.Stores})` (`ui_control_plane_note`, in the core and in a window replica).
That now also **pokes** the thread. The next gather **waits for a pass that started after the
poke**: until then it does not run, and the last result stays. Nothing blocks: the supervisor and
the window just check again on their next tick or frame, and the thread wakes the main thread when
it publishes.

## The rules

1. **A miss is never "absent".** It makes the gather incomplete; nothing reads a miss as a missing
   file, an empty folder or a non-credential.
2. **No cache latches a miss.** A cache filled during a snapshot read (`claude_marked`,
   `agy_marked_cached` today; `scope_canon_cache`, `manifest_load` and the harness lookups in PR 2)
   is bypassed, not written.
3. **The gather never writes.** A store's load that would migrate or save (grants' Safety Dial
   migration when `grants.json` is missing) does not, and does not mark itself loaded, while the
   gather reads the snapshot; the next command's load does it.
4. **Credentials are refused on the thread, before their bytes are read.** The gather builds a
   `Credential_Snapshot` (`core/settings_files.odin:214`) from the snapshot at its end and hands it
   to the thread only when it had no miss. The thread reads no file until it has one, refuses by
   inode and by real path (`credential_path_snap`) before it reads, and checks again on every pass.
   The gather still runs its own credential checks on what the snapshot says.
5. **Launches stay live.** A launch, a command and a write never read the snapshot: only a
   supervisor gather's converted parts do.

`fsnap_check()` verifies a snapshot: keys well formed, no credential entry holds bytes, a read's
bytes match its `fstat` size, generations and pokes only move forward. The thread runs it on every
snapshot it publishes in test builds; tests run it too.

## Three pull requests

### PR 1: the snapshot thread, the instructions part converted

The biggest part by calls (219 of about 280 on a switch). `src/core/fsnap.odin` (the module: the
thread, recording, poke and gate, misses, credential refusal, `fsnap_check`); the instructions
part's helpers branch to it; two arenas for the stores' gather. The other parts still read the
disk. No API or wire change. Deletes the two read loops and `check_lstat` (see Removed); the
frame-keyed account caches only stop keeping what a snapshot read made (PR 2 deletes them).

Tests (each shown to fail on the bug or a deliberate fault first):

- **Reference twin.** After passes, the instructions the gather builds from the snapshot equal the
  ones it builds from the disk, on fixtures with several projects, symlinks, missing files and a
  credential file.
- **Stall.** With every project path stalled (`frame_io_stall_set`), the instructions part
  completes with zero filesystem calls in its part (`frame_io`).
- **Miss.** A `sometimes` counter shows the incomplete path ran; a new file appears after the next
  pass.
- **Poke and gate.** A command writes an instruction file; while the pass after the poke is held,
  the last result stays; the next gather after it shows the file.
- **No credential bytes.** A credential hard-linked under a project is in the snapshot with no
  bytes.
- **No latching.** A miss in a `claude_marked` lookup leaves its cache unwritten; grants are not
  migrated by a gather and are by the next command's load.

### PR 2: the other parts of the stores' gather, then Settings and Atlas

Convert, in order of measured calls: catalog, harnesses, pi extensions, applied evidence, grants;
then the Settings inventory (`ui_control_plane_gather_settings`) and Atlas's lists, each with two
arenas. Guards: `scope_canon_cache` (`core/scope.odin:153`) is not filled by a gather;
`manifest_load` (`core/pi_integration.odin:301`) and the shell lookup on a negative
`harness_installed` (`core/harness.odin:272-283`) do not latch a miss; the census of ~20 caches is
audited. About 10 helpers that open, `fstat` and read move to the one `fsnap_read`. Deletes
every PR 2 row of the Removed table: the series should end with fewer lines than it started. Tests: the same
four (twin, stall, miss, gate) per part, extended rather than copied. At the end
`frame_io_baseline_project_switch` asserts zero calls in every part, and the frame-I/O check stops
being report only: in a test build a filesystem call in a supervisor gather fails the test.

### PR 3: the core sends the control plane; the window's gather goes

The window stops gathering: `ui_window_view` reads the core's result. The core gathers (from its
snapshot) whenever a window is attached, not only while a browser subscribes, and the window's own
snapshot thread and gather are deleted. Test: a scene switches projects with the core's snapshot
held and the window keeps drawing; a twin test compares the window's view from the section with
the core's own.

As built: the core gathers at the end of each inbox drain while a window over `core.sock` is
attached (`ui_cp_window_tick`) and sends the `control_plane` section, cached on a generation that
moves only when a part was gathered again (`ui_cp_section`). Its hello lists `control_plane_v1`.
Kept, for now:

- **The fallback.** A window whose core lacks the feature (Use previous core, a handover's
  predecessor) gathers its own, as before; its Atlas Mods says to update the core (the mod-list
  poll is gone). To delete with the next cut of the oldest supported core.
- **The window's snapshot thread.** Its worktrees and Changes part (`wt_where`) still reads through
  the window's own snapshot; only that part does.
- **In process** the window reads the core's own gather (one process, one copy): no section.
- `claude_accounts_refresh` in a replica stays: the window's Settings rows read the accounts too.

The gather also left process globals the window's views read: pi's restart bar compared the tab's
extensions with `pi_optional_present`, which only the window's own gather filled. The section carries
the core's mask (`pi_extras`), and `pi_reload_extras` reads it in a fed window.

The window takes a section only on its own replica (`replica_cp_take`, never a machine's mirror),
decoded apart from the rest: one it can't read or show, `null`, or a `state.full` without one leaves
it gathering its own; abandoning the core for the in-process fallback drops it. A delta can carry a
new focus before the core's section for it: the window shows that focus loading until the section's
`focus_project` and `harness` are its own. What the core's gather reads and no command moved moves
the key too: a mod's use or drift (coalesced, once a second: `mod_host_tick`), and the harness rows,
which the core now looks at for a window over `core.sock` on Settings and the setup sheet
(`core_live_tick`, again at its Refresh). The section's shape is pinned to the feature name
(`control_plane_shape_is_its_feature`).

Tests: `cp-window` (two processes; one check per bug: the Ship's Log, the runtime column, the mods'
catalog tools, a change made outside the window's UI tree with its undo, a mod's use count), the
twin and the frame check (`fsnap_window_view_is_the_cores`), the audience
(`state_wire_control_plane_window_only`), the section's decoding (`state_read_control_plane_on_its_own`,
`state_read_control_plane_of_another_focus`, `client_core_control_plane_needs_the_subscribe`), the
harness rows (`harness_rows_for_a_window_apart`).

## Removed

The snapshot replaces the caches, timers and duplicates that exist to make the gather's disk reads
cheap. Each goes in the PR that converts its last gather reader. A cache stays only where commands,
launches or a worker still read the disk through it, and says why. The domain logic (skills,
subagents, customization, catalog parsing, the safety checks shared with write commands) stays and
reads through `fsnap` in the gather. Lines are at 8c5bbee2.

| What | Where | PR | Why it goes, or why it stays |
|---|---|---|---|
| The open, `fstat`, bounded-read loops of `memory_read_text_nofollow` and `customization_read_native_bounded` | `core/memory_write.odin:724`, `core/customization.odin:456` | 1 | one `fsnap_read_disk` for both sides |
| `check_lstat`, a copy of `memory_is_symlink_path` | `core/customization.odin:156` | 1 | duplicate |
| The open/`fstat`/read loops of `ledger_read_file`, `json_store_read`, `scope_read_small_file`, `subagent_read_file_bounded_nofollow`, `review_read_text_bounded` | the `posix.read` sites in `ioprocs.txt` | 2 | done: `path_read` (one `fsnap_read_disk` for both sides). `mod_read_tail_nofollow` and `memory_open_regular_fd` are not on the frame's path: they stay. `skill_scan_assets_walk` is (the Settings inventory's asset trust): in a gather `skill_scan_assets` runs its checks on the snapshot instead (`skill_scan_assets_snap`); commands keep the fd walk |
| `UI_CP_REFRESH` (3 s) and `UI_CP_ATLAS_REFRESH` (60 s) as re-gather timers | `core/ui_supervisor.odin:653-654`, uses at 546-547, 625, 632-633 | 2 | a gather runs when a pass changed an entry or answered a poke; PR 1 keeps them because the other parts still read the disk |
| `ui_control_plane_part_rev` (the coarse `.Stores`/`.Atlas` counters) as a re-gather trigger | `core/ui_control_plane.odin:36`, `core/ui_supervisor.odin:625, 632-633` | stays (PR 2) | a whole gather (stores, Atlas, Settings) from a warm snapshot costs ~27 ms with 32 projects, the Settings inventory ~22 ms of it, so it is not run on every `state.version`. Each part's gather is keyed on what it reads (`Ui_Cp_Key`): the snapshot's `moved`, the part revisions (every bump also pokes the snapshot), `ui_control_plane_inputs` (moved at the in-memory inputs' write sites: pi's models, pi's version, Codex's login, the checklist, Claude Code's lists, the mods breaker, a replica's `live`/`settings`/`reload` sections), `settings_gen`, the ledger's generation (its write pokes) and a hash of the project rows. Settings keeps its own key |
| The gathers' `fs_real_memo` installs | `core/ui_control_plane.odin:304-307, 338-341, 366-369` | 2 | `Real` entries dedupe it; the memo itself stays for `settings_file_rows` (`core/settings_files.odin:696`, a command) |
| `skills_snapshot` and its stat signatures, `skills_snapshot_disk_scans` | `core/skills.odin:872-990`, its checks at 1166 and 1219 | stays (PR 2) | not measured on a launch yet; launches and commands use it outside the gather. A scan that missed in a gather is never kept (`skills_scan_all_locked`) |
| `memory_snapshot` and its slot stat checks | `core/memory_snapshot.odin:117-200`, `memory_snapshot_ensure_fresh_locked` at 334 | stays (PR 2) | commands and the memory tools use it; its tests count its disk reads. A refresh that missed in a gather is never kept |
| `pending_proposals_cache`, `rejection_cache` and their stat checks | `core/pending_proposals.odin:87`, `core/rejections.odin:54` | stays (PR 2) | commands use them; a load that missed in a gather is never kept. Deleting them means rewriting their I/O counter tests |
| pi's `manifest`/`manifest_dir` read-once memo | `core/pi_integration.odin:215-217, 303-322` | stays (PR 2) | `pi_reload_extras` (the restart bar, every frame) reads it without the disk. A gather's miss is not kept (read again next time). Gone: hashing the whole integration on every load for the views; `pi_integration_stamp` hashes once, for tokens |
| `accounts_cache` (per frame) and its `claude_accounts_gen` key | `core/claude_accounts.odin:224, 288, 315-334` | stays (PR 2) | `web_view`, `usage`, `sessions` and the settings rows call `claude_accounts` many times a frame outside the gather: without it each call looks at the disk. A list made in a gather is never kept (PR 1) |
| agy's `list_cache`, `dirs_cache`, `models_cache` (per frame) | `core/agy_accounts.odin:544, 794, 502` | stays (PR 2) | same as `accounts_cache` |
| agy's `file_cache` | `core/agy_accounts.odin:445` | stays (PR 2) | same as `accounts_cache`; the gather reads the accounts file through `path_read` |
| `scope_canon_cache` | `core/scope.odin:45, 153` | stays | the memory sync worker resolves thousands of paths through it; only the gather's use goes (PR 2: it reads `Real` entries and never fills the cache) |
| `claude_marked`'s and `agy_marked_cached`'s one-second marks | `core/claude_reload.odin:242`, `core/agy_accounts.odin:849` | stays | file trees and changes lists check many paths a second through them; the gather bypasses them (PR 1) |
| The window's own gather: `ui_window_view`'s call of `ui_supervisor_cp`, its snapshot thread, the two arenas there | `core/ui_supervisor.odin:551-562` | 3 | the window reads the core's `control_plane` section |
| `client_mods` and its 2 s/15 s mod-list poll | `client_core.odin:193-251` | 3 | the mod list is in the core's `control_plane` |
| The window's duplicated store loads: `delegation_view_snapshot` reading `grants.json` in a replica, `claude_accounts_refresh` in a replica | `core/delegation.odin:1353`, `core/ui_control_plane.odin:280` | 3 | the core's section carries them |

## API impact

**None until PR 3.** PRs 1 and 2 change no command, event, wire message or schema.

PR 3 adds, on the existing state stream:

- **One new state section, `control_plane`**, sent only on a window link (not to browsers, which
  already get the views from the supervisor), cached like `web_view_cached`
  (`core/state_wire.odin:294`): computed by the core's supervisor from its snapshot, keyed by its
  generation, and sent in `state.full` and as a `state.delta` when it moves.
- **Its body**: the `Ui_Control_Plane` fields the window's views read today, with the whitelist
  `ui_view.odin` already applies (never an account hash, never a flag, never a credential path).
- **`schema/released-v1.json`**: the `sections` list gains `control_plane` and its types (a
  deliberate pre-1.0 re-cut, `docs/DEVELOPING.md`). `PROTOCOL_VERSION` stays 1. The holder handshake
  (`schema/released-holder.json`) does not change.
- `docs/GUIDE.md`: nothing user-visible changes beyond the window not freezing.

## Why not the big plan

Revision 2 built an index of per-kind tables, a worker pool with three lanes, per-table
generations, a launch deadline, projections and seven new `State` fields: about 8,600 lines of code
and 4,900 of tests over 12 PRs, to keep a few hundred files fresh. The gather already knows which files it needs; it only reads them on the
wrong thread. Recording what it asks for and keeping those answers fresh on one thread fixes the
freeze with the gather's code unchanged, in about 1,100 lines, and every later step (the core
sending the result) is the same as in the big plan, minus the index.
