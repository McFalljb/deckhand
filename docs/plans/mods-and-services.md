# Deckhand mods page and services: design and plan

Status (2026-12-18): **design, revision 3** (after the Fable 5.2 re-review, §12). No app code has
changed. Decided so far: the design, P1 and P2 with their API (§10), Spike S1's result (§11), and
**P3's API** (§12.2). P3 can be built from §4, §5 and §6 as written. The API of P4, P5 and P6, and
C3, still need the user's approval before they are built (§5).

Revision 2 was investigated at `origin/main` 10f55fc3. Citations added in revision 3 name their
tree: **polish** is `polish-v2-int` at d43f7dfd (newer, so its line numbers are used), **main** is
`main` at 973f7865. Older citations are 10f55fc3's and may have moved by a few lines.

Two requests from the user, in their words:

> "I don't see anywhere to view what mods are installed and running on the system?? where is
> that at? it would be cool to have something in the left hand side you can click that would take
> you to a page with all the mods their names, status, description, etc... in cards and mods can
> decide what happens when you click the card or something. like for work I have a mod that spins
> up a webserver and runs it in the background to manage my github prs."

> "it would be awesome if deckhand managed stuff like that acted like a little systemd daemon to
> hold webservers that are spun up by agents or mods so they survive reboots and we can customize
> their lifecycle etc.."

**The short answer.** Part A adds a **Mods** page to the Bridge's navigation: a grid of cards, one
per mod, read from the same data as Settings › Safety › Mods. A mod may choose what its card opens
from a short, fixed list. Part B adds **services**: long-running programs that Deckhand keeps
alive. Each service runs under the session holder, which keeps it alive across core restarts. Its
output goes straight to a log file. The core applies the restart policy, and a login agent starts
services again after a reboot. The holder's code and wire do not change.

Contents: 1 Problem and goals · 2 Current state · 3 Part A: the Mods page · 4 Part B: services ·
5 API changes · 6 Phases · 7 Open questions · 8 Alternatives · 9 Review · 10 Decisions ·
11 Spike S1 · 12 Re-review and decisions

---

## 1. Problem and goals

**Goals**

- G1. Mods are easy to find. A **Mods** entry in the Bridge's navigation (beside **All jobs** and
  **Usage**) opens a page of cards. Each card shows the mod's name, status, description, version,
  last use and what it may do.
- G2. A mod can choose what its card opens: its details, one of its actions, its service's page,
  or a local web page. A tab that a card opens says so for as long as it exists.
- G3. Deckhand keeps long-running programs alive like a small systemd. These are **services**:
  web servers that the user, mods or agents start. Each has a restart policy, a start policy
  (at login, with Deckhand, or by hand), a log and a status.
- G4. Services survive what sessions survive (window close, core crash, update), and also a
  reboot: a login agent starts them again.
- G5. Authority stays explicit. Every program a service runs was approved by the local user, by
  the hash of its spec. This applies to user, mod and project services alike, and covers
  persistent services, services that start at login, and services an agent starts.
- G6. Parity: every button is a command, so agents, Atlas and scripts can do what the UI does
  (ROADMAP principle 1).

**Non-goals (v1)**

- Processes that literally survive a reboot. Nothing can. "Survive reboots" means *start again at
  login*.
- Starting services before login (a LaunchDaemon, root). Services run as the user, in the user's
  login session.
- Containers, cgroups, sandboxing or network isolation. A service is trusted once approved, as an
  exec mod is.
- An agent running a command line of its choice as a service. Agents start services **by name**,
  from declarations the user approved (§4.6).
- Serving a service through web access, or to a phone.
- Seeing or controlling another machine's services from this one (deferred, §4.11).
- A mod drawing its whole card, or a page of its own inside the Mods page (deferred, §9).

---

## 2. Current state

### 2.1 Mods

| What | Where | Note |
|---|---|---|
| Manifest | `mod.toml`: `id`, `version`, `api`, `name` (≤128), `description` (≤512), `created_by`, `claim`, `metric`, `baseline_metric`, `enabled`, `capabilities` (`Mod_Manifest`, `src/core/mod_host.odin:91`) | A strict line parser: **unknown keys and any section but `[mod]` are refused** (`mod_host.odin:864-980`) |
| Status | `Loaded`, `Disabled`, `Pending_Approval`, `Disabled_Blame`, `Out_Of_Band`, `Error`; derived in one place (`mod_status`, `mod_host.odin:310`) | One source of truth |
| Approval | SHA-256 over `mod.toml`, `init.lua` and `ui/` only (`mod_host.odin:193`); `mod_approve` is `User_Here` (`command_table.odin:435`) | Files a mod runs beyond those three are not hashed |
| Load gate | `.Exec` alone waits for approval of the exact bytes on every Safety Dial setting (`mod_host.odin:2093-2101`). Otherwise **Free loads anything**. `MOD_CAPS_RUN_CODE` (`mod_host.odin:2887`) marks the code-running capabilities for granted edits | A new capability that runs programs must join both places |
| Capabilities | `display`, `read_state`, `focus`, `send_text`, `run_process`, `file_write`, `network`, `harness_overlay`, `exec` (`src/core/mod_caller.odin:25-37`); fail-closed command map (`mod_caller.odin:169`) | `network` already lets a mod `browser_open` any URL (`mod_caller.odin:215`) |
| Mod UI | panels, bars, styles (`src/core/mod_surfaces.odin`), palette actions (`mod_register_action`), `ui/**.lua` components (docs/UI-API.md) | A click sends `mod.action`: the mod acts as itself (`mod_caller.odin:297`) |
| Listing | `mod_list` (Query); the window reads `atlas.mods` (`Atlas_Wire_Mod`, `src/core/atlas_wire.odin:371`): name, version, description, status, hold, hash, caps, pending caps, errors, uses, last used, last error, host mode, actions | The data a card needs exists already |
| "Needs you" count | `mod_pending_count_fast` (`mod_host.odin:372-380`) counts pending, changed outside Deckhand, or with a candidate. It does **not** count quarantined or error | |
| The only UI | Settings › Safety › Mods (`ui/deckhand/components/settings.lua:282-320`); Atlas's Inbox for pending ones | |
| Navigation | `deckhand.navigation` (`ui/deckhand/components/navigation.lua:13-18`); global pages are left tabs `docks`, `inventory`, `all_jobs` (`ui/deckhand/root.lua:88-91, 227`; `Left_Tab`, `src/core/state.odin:283`) | |

### 2.2 How a long-running program can run today

| Way | What happens to the server | Source |
|---|---|---|
| `deck.exec` from the mod (`mod_exec`) | **Killed** after at most 24 h (`timeout_s`), and on every update or core handover (`serve_stop` calls `mod_exec_shutdown`, `src/coremain/serve.odin:376`). Also killed on Stop All, on a mod-host restart, reload or disable, and on token revoke. After a core crash it is reaped at the next start (`mod_exec.odin:268`), and mods start **paused**. Its output arrives only when it ends, capped at 1 MiB. Nothing restarts it | `src/core/mod_exec.odin:1-25` |
| A shell tab | Survives window close, core crash and updates (the holder). Ends at Stop All, logout and reboot. A restored shell **starts fresh**: the server is not run again | GUIDE.md "How Deckhand runs" |
| An app tab (`.deckhand/apps.json`) | Ends when the window closes or updates. Agents open apps **by name only**, in their own session (`new_app_tab`, `command_table.odin:271`) | docs/ENGINE-BRIDGE.md |
| pi background shells | End with the agent's turn or process | GUIDE.md |
| A job | Bounded runs; not a daemon | docs/ATLAS.md §4–5 |

### 2.3 Process lifetime and authority today

- **Tab agents are `Panel` callers.** `.Anyone` commands exclude `Panel` and `App`
  (`command_table.odin:503`), so a pi, Claude or Codex tab cannot call `new_shell_tab`,
  `send_text` or `job_create` (`command_table.odin:46, 58, 207`). Their reach beyond their own
  shell is `Own_Session` commands and apps opened by name.
- **The holder** (`src/holder`) keeps PTY children across core crashes, updates and its own
  re-exec. Each child is a session leader (`pgid == pid`, `src/holder/spawn.odin`). The holder is a
  launchd job per login, and it exits 10 s after it has no core and no running terminal
  (`holder.odin:44`). It holds no policy (plans/background-core.md §3). It relaunches a crashed
  core (`src/holder/supervisor.odin:1-27`). Its child gets the PTY's slave as fds 0, 1 and 2 and
  as its controlling terminal (`forkpty`, polish `src/holder/spawn.odin:36, 62`).
- **`GOODBYE{shutdown}`** (Stop All): the holder closes every master, sends `SIGHUP` **to each
  child's pid only**, waits `shutdown_wait` (1 s), and exits (`holder.odin:85, 982-995,
  1076-1084`). A child that ignores `SIGHUP` outlives Deckhand.
- **Stop All has two call sites.** The background core's `serve_stop` (polish
  `src/coremain/serve.odin:367`), and the in-process window's quit when **Run sessions in a
  background core** is off (polish `src/main.odin:1066`; main `src/main.odin:1044`). Each calls
  `holder_shutdown()` itself.
- **The holder wire.** The bootstrap kinds are frozen (`src/holderwire/schema.odin:81-94`); the
  rest is grow-only. `SPAWN` and `SIGNAL{target: pid|pgroup}` exist (`schema.odin:95-115`). A
  holder change needs a `HOLDER_REV` bump (now 10, `holder.odin:39`). The holder ignores `SIGNAL`
  for a terminal whose child it has reaped, even when other members of its group still run
  (polish `src/holder/holder.odin:765`). `WELCOME` lists each terminal's `pid` and `pgid` (polish
  `src/holderwire/wire.odin:138-141`) and the holder's `instance` (`wire.odin:156`).
- **Terminal ids repeat across holders.** Two holders both number from 1, so a saved id means
  something only with the holder instance it was saved with (polish `holder_adopt.odin:349-350`).
- **`tokens.json`** records what each held terminal was started as. Its reader accepts six kinds
  (`shell`, `pi`, `claude`, `codex`, `agy`, `copilot`) and refuses the **whole file** on any other
  (`"bad kind"`, `tokens_load`, polish and main `src/core/socket.odin:2369, 2377`).
  `socket_tokens_enable` then trusts nothing and saves the file again, empty (polish
  `socket.odin:2059-2079`). Agent tabs without a record are not adopted (polish and main
  `holder_adopt.odin:383`).
- **Adoption is driven by tabs.** After a core start, terminals that no restored tab claimed are
  either hung up (when nothing can be lost) or "kept unseen" until Stop All
  (`held_release_unclaimed`, polish `holder_client.odin:207`, used at polish
  `holder_adopt.odin:424`). A terminal is hung up when it has ended, or when the saved workspace
  restored cleanly, was saved with this holder and listed it.
- **A holder that stops answering.** At launch, the tabs whose processes a non-attaching holder
  keeps wait (`held_away`, polish `holder_adopt.odin:340-347`), and their text says "It isn't
  started here, so it never runs twice" (`HELD_AWAY_TEXT`, polish `holder_client.odin:898`). That
  is not the whole rule: `holder_hung_tick` (polish `holder_client.odin:1811`) starts those tabs
  fresh once the holder has not attached for `PONG_TIMEOUT` (30 s, polish
  `src/holderwire/wire.odin:44`), although the old processes may still run in it. Stopping a
  holder from another build (`holder_replace`) also clears them.
- **The core** exits after 10 idle minutes (`core_loop.odin:207`). Several facts hold it up
  (`Idle_Facts`, `core_loop.odin:209`).
- **No login agent exists.** The launchd jobs use unique labels and their plists are removed
  (`src/core/launchd_darwin.odin:9`). `~/Library/LaunchAgents` is never written
  (`src/core/launchd_test.odin:6`). An SMAppService login agent was deferred to **M5** (ROADMAP
  Phase 6). On Linux the core's systemd user unit is never enabled; linger is the user's choice
  (`src/core/launch_linux.odin:1-25`).
- **The listener check** `page_listener_owned` (`machine_page.odin:403-421`) looks at one pid's
  first 1024 fds, for a TCP listener on IPv4 127.0.0.1 only, and only on Darwin: on Linux it
  returns false.
- **Keep sessions running when Deckhand quits** (`set_keep_sessions`, `User`) decides whether
  tab processes go to the holder (polish `holder_client.odin:842-846`). It is on by default, and
  off in test mode unless a scene turns it on (polish `commands.odin:350-352`).

### 2.4 Gaps

1. Nothing in the main UI lists mods.
2. A mod cannot say what clicking it does.
3. No program can run "for good": each way in §2.2 ends on an update, Stop All, a reboot, or
   sooner.
4. Deckhand has no restart policy, health check, port check or rotated log for a program that is
   not a tab.
5. Nothing runs at login.

---

## 3. Part A: the Mods page

### 3.1 Where it is

- A **Mods** button in `deckhand.navigation`, between **All jobs** and **Usage**.
- Its badge counts the mods that need you, worked out in the component from `atlas.mods`
  statuses: pending approval, changed outside Deckhand, quarantined, and error.
  `mod_pending_count_fast` is not used, because it leaves out quarantined and error (§2.1).
- In a short window it shows only the icon, as the others do.
- It opens a global page, as All jobs does: the new left tab `mods` (`set_left_tab{tab:"mods"}`),
  drawn by `canvas()` in `root.lua` from a new component `deckhand.mods`. The palette has **Show
  mods**.
- **Settings › Safety › Mods** keeps its global switches (Lua mods enabled, Mods may hide rows,
  the Safety Dial, Pause, Run check, Reload all, Restart without mods). Its list is replaced by
  **Open Mods page →**. The `settings_mods` focus target opens the Mods page.

### 3.2 The page

A contained, centred column (max width ~1100 px), as Dry Docks and Usage use:

1. **Header.** "Mods" · *N installed · M on* · **Check mods**, **Reload all**, **Settings…**.
   When mods are paused, a bar says "Mods are paused" with **Resume**. When Lua mods are off, a
   bar says "Lua mods are off" with **Turn on…**, which opens Settings because that switch is
   `User_Here`.
2. **Filter.** Shown from 9 mods on: a search field and chips: **All**, **Needs you**, **On**,
   **Off**.
3. **Grid.** Cards, 1–3 columns by width. The order is stable, so a card does not move under the
   pointer: those that need you first, then on, then off, and by name within each group.

**A card**, drawn by bundled code only:

```
┌──────────────────────────────────────────────┐
│ [icon] PR Dashboard            v1.4 · ● On   │
│ Made by you                                  │  ← origin line, from created_by
│ Serves a GitHub PR dashboard on localhost.   │  ← description, 3 lines, then "…"
│ [service] [network]          Used 2 h ago    │  ← exec and service in amber
│ ● Service running · :8787 · up 3 d           │  ← only with services (Part B)
│ Opens its server's page in a browser tab [⏻] ⋯│ ← open label (bundled text); toggle; menu
└──────────────────────────────────────────────┘
```

- **Status pill** (from `mod_status`; Settings' words):

  | `mod_status` | Pill | Tone |
  |---|---|---|
  | `Loaded` | On | done |
  | `Disabled` | Off | muted |
  | `Pending_Approval` | Needs approval | waiting |
  | `Disabled_Blame` | Quarantined | error |
  | `Out_Of_Band` | Changed outside Deckhand | error |
  | `Error` | Error | error |
  | (any, while mods are paused) | Paused | waiting |

- **Toggle**: `mod_disable` when on. When off and approved, `mod_approve` with its hash. When
  pending, the toggle is **Review…**, which opens the details: the toggle never approves new
  capabilities.
- **⋯ menu**: Details, Reload, View init.lua, Revert, Disable (the commands Settings uses).
- **Errors**: the last error on one line, plus "3 errors in a row: quarantined" when blamed.
- **Click** (outside the controls) runs the mod's open action (§3.4); the default is **Details**.

**Details** open as a drawer on wide windows and as a full page on narrow ones. They hold the
detail from Settings, moved into a shared component `deckhand.mod_detail` that both pages use.
Which mod's details are open is **core view state**: `view.page_detail {page, id}`, set by
`set_page_detail` and by `mod_open` when the target is details. So a script, Atlas or a reconnect
sees and restores the same drawer.

**States**

| State | What shows |
|---|---|
| Empty | "No mods yet. A mod adds panels, palette actions or background services to Deckhand." **Browse examples** · **Ask Atlas to make one** · a link to GUIDE "Extensions & mods" |
| Loading | Skeleton cards until `atlas.mods` arrives |
| `mod_list` failed | One error card with **Retry** |
| Needs approval | An amber border, "Requests: exec, service", **Review…** |
| Mods off or paused | The header bar; cards dimmed but readable |
| Web and phone | One column. Approve, Enable, Reload, View init.lua and Revert are disabled with "At your Mac". Disable and Pause stay. `service:` and `url:` opens are disabled with "At your Mac" |

### 3.3 Data the page needs, and who sees it

| Datum | Exists? | Source | Who sees it |
|---|---|---|---|
| The mod list (`Atlas_Wire_Mod`) | yes | `atlas.mods` | UI clients (window, paired browser); `mod_list` for Query callers, as today |
| `icon`, `open` | **new** | `mod.toml` (§3.4), added to `Atlas_Wire_Mod` | UI clients only |
| Its services | **new** | the `services` state section (§4.9) | as §4.9 says |
| `view.page_detail` | **new** | core view state | UI clients |

No mod-supplied text is added to `get_state`. Mod panels and bars already stay out of it
(`mod_surfaces.odin:11-13`).

### 3.4 `mod.toml` additions

Two optional flat keys. They are flat because the parser accepts only `[mod]`. An older Deckhand
refuses a mod that uses them ("unknown key"), which is acceptable: mods are local and updated
with the app. Both keys are in `mod.toml`, so the approval hash covers them, and a mod that does
not use them keeps its hash.

| Key | Validation | Default |
|---|---|---|
| `icon` | One name from the bundled icon set (`src/icons.odin`); any other value is refused | `puzzle` (new icon) |
| `open` | One of the forms below; anything else is refused at parse time | `details` |

| `open` form | Click does | Rules |
|---|---|---|
| `details` | Opens the details | — |
| `action:<action_id>` | `mod.action{mod_id, action_id}`: the mod runs it under its own token | The mod must have registered it, else the click opens Details with "This mod has no action <id> right now" |
| `service:<name>` | Opens that service's `open` URL in a browser tab | The service is this mod's, approved and running, and its port passes the owner check (§4.4). Otherwise: "PR Dashboard's server is stopped" with **Start** |
| `url:<url>` | Opens the URL in a browser tab | `http` or `https`, host `127.0.0.1`, `localhost` or `[::1]`, port 1024–65535, no `user:pass@`, ≤ 512 bytes |

`url:` is limited to loopback **as a scope cut, not as a security control.** A loopback page can
redirect anywhere, and a mod with `network` can already open any URL. The card's purpose is local
pages. The control is the origin label (§3.5).

The tab opens as the user, in the session on screen. If that is Home or another machine's
session, it opens in the last of this Mac's sessions the user looked at, or in a new chat when
none is open. This is the rule `machine_page.odin:17-20` follows for **Open web page…**.

### 3.5 What keeps a card's click honest

- **The click is the user's; the effect is the mod's.** `mod_open{mod_id}` is a `User` command.
  The core reads the target from the **approved** manifest, never from the request, so a pending
  or drifted version cannot change where a click goes. `mod_open` joins `MOD_DENIED_COMMANDS`, so
  a mod cannot "click" itself.
- **The label is Deckhand's.** Bundled code writes it: "Opens its server's page in a browser
  tab", "Runs Sync PRs", "Opens 127.0.0.1:8787". A mod's own text never makes up this label.
- **A persistent origin label.** A tab that a card opened carries "Opened by mod PR Dashboard",
  drawn with the native `origin_label` node, which no Lua file can place (docs/UI-API.md
  "Protected host boundaries"). The label stays for the tab's whole life, through redirects and
  navigations, in the tab strip and beside the address field. The user can always tell that a
  page came from a mod and see its real address. That is the defence against a mod posing as a
  site, whatever URL the mod chose.
- **Rate limit.** One tab per click. While a tab the card opened is loading, a second click
  focuses that tab.

### 3.6 Parity and docs

| UI | Command |
|---|---|
| Open the Mods page | `set_left_tab{tab:"mods"}` (new enum value) |
| Click a card | `mod_open{mod_id}` (new) |
| Open or close details | `set_page_detail{page:"mods", id}` (new; `""` closes) |
| Toggle, Approve, Disable, Revert, Reload, Check | existing `mod_*` commands |
| Filter and search | window view state, as the jobs filter is |

Docs:
- GUIDE.md: "The Mods page" under "Extensions & mods". The Settings paragraph shrinks to the
  switches. "Mods and capabilities" gains `icon`, `open` and `mod_open`. The Bridge list
  (GUIDE.md:76) gains **Mods** and **Services**.
- PROTOCOL.md: the new commands.

`src/docs_test.odin` fails until both are written.

---

## 4. Part B: services

### 4.1 Terms

- **Service**: a program that Deckhand starts, watches and starts again by policy. It has no tab.
  It runs as the user.
- **Spec**: the approved description of a service, with a **spec hash** (§4.2).
- **Owner**: *you* (`u/<name>`, P3), *a mod* (`m/<mod_id>/<name>`, P5) or *a project*
  (`p/<project_id>/<name>`, P4).
- **Instance lifetime**: *persistent* (it keeps its start policy) or, from P4, *session-bound* (a
  project service that an agent started: it stops when that session closes).
- **Supervisor**: the core code that applies the policy (§4.4).
- **Group**: the service's process group. Its leader is the program `svc-run` became
  (`pgid == pid`); its members are everything the program started that stayed in the group.
- **Login agent** (P6): the launchd (macOS) or systemd (Linux) entry that starts the core at
  login with no window. It is shared with M5.
- **Services need Keep sessions running.** The holder is the only process keeper (§4.4). With the
  setting off, `service_start` is refused with "Services need Keep sessions running (Settings ›
  Sessions & files)", and no start policy applies.

### 4.2 Data model

A spec is a flat TOML file, parsed by the same strict line parser as `mod.toml`, so unknown keys
are refused. P3 accepts the keys marked P3; a later key is refused until its phase adds it.

| Key | Phase | Rules | Default |
|---|---|---|---|
| `name` | P3 | ≤ 80, one line, sanitized | required |
| `description` | P3 | ≤ 512, sanitized | "" |
| `argv` | P3 | ≤ 64 items, ≤ 16 KiB. **`argv[0]` is resolved to an absolute path when the spec is saved (approved)**, and that path is part of the hash. A missing program at start is a start error (§4.3) | `argv` or `cmd` |
| `cmd` | P3 | Run through the login shell, as `mod_exec` does (`shell_script_argv`, `src/core/commands.odin:3856`); the shell's absolute path is hashed | |
| `cwd` | P3 | Absolute, `~/…`, or relative to the owner's folder; never through a symlink out of a mod or project folder | the owner's folder, else `~` |
| `pass_env` | P3 | Names passed from Deckhand's login environment, as jobs' `script_env` (docs/ATLAS.md §3.7). `DECKHAND_*`/`PI_DESK_*` refused. Not allowed in project specs (P4) | [] |
| `ports` | P3 | ≤ 8, each 1024–65535. Declared and checked, not bound by Deckhand | [] |
| `open` | P3 | A loopback URL whose port is in `ports` | "" |
| `health` | P3 | `tcp:<port>`, with the port in `ports` | none: up = alive |
| `restart` | P3 | `always`, `on-failure` or `never`. Project specs: `on-failure` or `never` only (P4) | `on-failure` |
| `start` | P3, P6 | P3: `deckhand` (when the core starts, window or not) or `manual`. P6 adds `login`. Project specs: `manual` only (P4) | `deckhand` |
| `env` | later | `NAME=value`, ≤ 64. Values are **treated as secret** (§4.7). Not allowed in project specs | [] |
| `pin` | later | Files relative to `cwd` (≤ 32, ≤ 8 MiB in all) whose SHA-256 joins the spec hash | [] |
| `start_timeout_s` | later | 5–600: the longest `starting` may last before it counts as a failed start. P3 uses 60 s for every service | 60 |

Deferred until someone needs them (§9): `nice`, `max_memory_mb`, `stop_signal`, `log_max_mb`,
HTTP health checks. Until then: stop is always `SIGTERM`, grace 10 s; logs rotate at 10 MiB × 3.

**Where specs live**

| Owner | Phase | File | Approved with |
|---|---|---|---|
| You | P3 | `<data dir>/services/<name>/service.toml` | itself, when the local user saves it at the Mac (`service_save`, §4.6) |
| A project | P4 | `<project>/.deckhand/services/<name>.toml` | itself, by hash, at the Mac. Agents may write these files, and approval is what makes them run |
| A mod | P5 | `<mod dir>/services/<name>.toml` | the mod: one hash, one **Approve** (§4.6) |

**Spec hash** = SHA-256 of:
`"deckhand-service-v1\x00" || len(toml) || ":" || toml || "\x00argv0\x00" || resolved argv[0]`.
When `pin` arrives it appends `"\x00pin\x00" || for each pin, sorted by path: path || "\x00" ||
sha256(file)`. A spec without `pin` keeps its hash.

**Each spawn re-hashes the bytes it parses.** The core reads the spec file once, hashes those
bytes with the resolved `argv[0]` recorded at approval, and parses the same bytes. It starts the
service only if that hash is the approved hash. So an edit between approval and start, or
between two starts, never runs. A spec whose file no longer matches shows **changed: review** on
its card; the approved version, if running, keeps running (§4.3).

**Mod hash** (B18, P5): when a mod has a `services/` folder, a new segment
`"\x00services\x00" || for each spec, sorted by name: name || "\x00" || its spec hash` is
appended. Pinned files' digests and the resolved `argv[0]` are therefore inside the mod's hash.
**Run check** (`mod_check`) re-hashes them, so an edited pinned file shows as *changed outside
Deckhand*. A mod with no `services/` folder keeps its hash.

**Registry**: `<data dir>/services.json` (0600, atomic) holds, for each id: approved hash, the
resolved `argv[0]`, owner, `created_by`, approved_at, `stopped_by_user`, counters, and **the
running instance**: `{holder_instance, terminal, pid, pgid, start_time, hash}`. `start_time` is
the process's start time (as `holder_pid_start` reads it), so a pid is never mistaken for another
process after reuse. P4 adds `pending_hash`, `enabled`, `proposed_by` (caller and session) and
the instance's `session`.

`services.json` is **the only file that records services.** `tokens.json` does not change: no
service entry, no new kind (§2.3: a released core would refuse the whole file). `services.json`
is not MAC'd. That is enough, because the claim (§4.4) also needs the live process to match: a
recorded `{pid, start_time}` that the holder of the recorded instance lists for that terminal.
A process that can write the user's data folder can already do more than that.

**Limits**:
- Persistent: at most 32 services per machine (P3) and 4 per mod (P5).
- Session-bound (P4): at most 4 running instances per session and **16 per machine**.
- Logs: 10 MiB × 3 per service. A cap across all services (512 MiB, the oldest rotated files
  going first) is deferred.

### 4.3 Lifecycle

| State | Phase | Meaning | Live process? |
|---|---|---|---|
| `pending` | P4 | A spec waits for approval and no approved version exists | no |
| `stopped` | P3 | Approved; not running | no |
| `waiting` | P3 | A start is due, but no holder is attached yet (the core is starting, or the holder is being launched). Not a failure: it starts when a holder attaches | no |
| `starting` | P3 | Spawned; waiting for its health check (or 3 s alive without one), at most the start timeout (60 s) | yes |
| `running` | P3 | Up and healthy | yes |
| `unhealthy` | P3 | Up; the last 3 health checks failed | yes |
| `stopping` | P3 | Stop signal sent to the group, with an **intent** (below); `SIGKILL` to the group after 10 s | yes |
| `backoff` | P3 | Not running; a start is due at `next_start` | no |
| `away` | P3 | The holder that keeps it is not answering. The process may still run there, so it is never started twice | unknown |
| `failed` | P3 | Held until the user acts: a crash loop or a refused start | no |

**Flags, not states.** `stopped_by_user` (P3): the user or a caller stopped it, so no start
policy applies until someone sends Start. It is P3's way to turn a service off; the `enabled`
switch (B6) comes in P4. `changed` (P3): the spec file's bytes no longer match the approved hash.
The card says **changed: review**; nothing new starts until the local user saves it again
(§4.2).

**The stop intent** decides what follows `stopping`:

| Intent | After the group is gone |
|---|---|
| `stop` (the user, an allowed caller, Stop All, session end) | `stopped`; `stopped_by_user` saved when a caller asked |
| `restart` (a caller's Restart) | `starting` at once; not counted as a failure |
| `recover` (unhealthy under `on-failure`/`always`, or the start timeout passed) | `backoff`; counted as a failure |
| `replace` (the local user saved a new spec) | `starting` on the new spec |
| `delete` (P3), `disable` (P4) | `stopped`, then removed or held |

**Stop wins.** A `stop` sent during any `stopping` replaces the intent, and nothing starts again
until someone sends Start. `stopped_by_user` survives core restarts.

**Rules**

- **Health while starting.** A TCP connect once a second, from the spawn until the first success
  (then `running`) or until the start timeout (then `recover`). This breaks the circle of "health
  checks start once healthy". Once `running`, checks run every 30 s with a 5 s timeout, on a
  worker thread. Three failures in a row mean `unhealthy`.
- **Restart policy on exit**:
  - `on-failure`: a non-zero exit, a signal, or `unhealthy` leads to `recover`.
  - `always`: also a zero exit.
  - `never`: `stopped`.
- **The group outlives its leader.** With `cmd = "cd x && npm start"`, the shell may exit while
  `node` still runs in its group and holds the port. So **on every exit and before every
  start**, the core lists the group and kills each member whose start time is at or before the
  observed exit (§4.4). A start never begins while a member of the previous instance's group
  runs.
- **Backoff**: 1 s, 2 s, 4 s … up to 5 min. It resets after 10 min in `running`.
- **Crash loop**: 5 failed starts within 10 min means `failed` ("keeps exiting: code 1"). It rings
  the bell with **Restart** and **Logs**. (A bell for slow failures, spread over more than 10
  min, is deferred.)
- **Start errors are transient.** A missing `cwd` (a volume not mounted yet) or a missing
  program is a start error. Each one goes to `backoff` and counts as a failure, so 5 in a row
  still means `failed`.
- **Waiting is not failing.** Two things make a start wait, uncounted: no holder attached yet
  (`waiting`), and, for the first start after the core starts, the login environment probe, as
  jobs wait for it (`jobs.odin`, `env_until`). Neither counts toward the crash loop.
- **A port in use** by another program means `backoff` with "Port 8787 is in use by <name>, pid
  N". Five in a row means `failed`. Deckhand never signals a process it did not start (§4.4).
  Two specs that declare the same port are refused when saved.
- **Holder not answering**: every service it keeps goes to `away`, and none is started
  elsewhere. Services do **not** follow `holder_hung_tick`: tabs start fresh after
  `PONG_TIMEOUT`, services stay `away` (§2.3). They leave `away` only when the holder is
  **proven gone**: `holder_alive` says no (its recorded pid runs nothing, or a process that is
  not the session holder that started then), or the user stopped it (`holder_replace`), or no
  recorded instance can still run (its leader gone, its run lock free). Then the group cleanup runs, and they go to `backoff` (uncounted). If the same holder attaches
  again, the claim (§4.4) takes them back.
- **A program that daemonizes itself.** If the main process exits 0 within 3 s while its
  declared port is still held by a process of its group, the service is `failed` with "It
  started a background copy of itself and exited. Run it in the foreground." Deckhand then stops
  the group (§4.4). A copy that left the group (`setsid`) is not seen by this check; it shows as
  "Port 8787 is in use by <name>".
- **An approved version keeps running.** In P3 a new hash comes only from the local user's save,
  and a `replace` stop follows at once. From P4 a proposed hash waits as `pending_hash` until it
  is approved.

### 4.4 Where the supervisor runs (recommendation: core policy, holder as process keeper)

| Option | Survives core crash and update | Holder change | Cost and risk |
|---|---|---|---|
| **A. A holder terminal per service as its process handle; output to a log file; policy in the core** (recommended) | yes | **none** | The PTY is unused for I/O; the core must claim service terminals explicitly (below) |
| B. New helper `deckhand-svcd` | yes | none | A new wire, new trust checks and a new upgrade path (plans/background-core.md §5, §7.3) |
| C. Policy in the holder | yes | **large**, a `HOLDER_REV` bump per tweak | Breaks "no policy"; a bug there ends every session |
| D. A LaunchAgent per service (`KeepAlive`) | yes | none | One Background Items notice per service, orphans after uninstall, secrets in plists, no health or port check, a different design on Linux |
| E. Core children adopted with kqueue after a restart | yes | none | Rebuilds the holder's adoption; non-children cannot be `waitpid`ed |

**How A works**

- **Spawn.** `holder_spawn(argv, cwd, env, 80, 24, 0, 0)` (polish `holder_client.odin:902`),
  with argv `[<serve bin>, "svc-run", "--log", <log path>, "--", <resolved argv>…]`. `svc-run` is
  a small subcommand of `deckhand-core-serve`. It:
  1. opens `<data dir>/services/<id>/logs/current.log` with `O_WRONLY|O_APPEND|O_CREAT` and
     mode 0600;
  1a. **takes the run lock**: `flock(LOCK_EX|LOCK_NB)` on `<data dir>/services/<id>/run.lock`,
     moved to fd 100 exactly (`dup2`, `SERVICE_RUN_LOCK_FD`) without close-on-exec, so the
     program and its children inherit it (as jobs' pi inherits theirs). Held already: "already
     running" in the log, exit 1;
  2. **keeps one PTY slave fd open**: `fcntl(0, F_DUPFD, 101)` puts a copy of the slave at fd
     101 or above, without close-on-exec;
  3. `dup2`s the log onto stdout and stderr;
  4. opens `/dev/null` as stdin;
  5. raises `RLIMIT_NOFILE`;
  6. writes a start line ("— started pid N, spec 3f2a…");
  7. `execv`s the program.

  The program has no terminal on its stdio, so it behaves as it would under systemd or launchd:
  no TTY colours, no interactive prompts. The PTY is the holder's **handle**: the child is a
  session leader (`pgid == pid`) whose controlling terminal is the PTY, and the holder reaps it
  and reports `EXITED`.

  **Why the kept slave fd.** On macOS a session leader with no slave fd open gets no `SIGHUP`
  when the master closes. The re-review reproduced it: a session leader with fds 0–2 redirected
  survived the master closing; with one slave fd kept open it got `SIGHUP`. With the fd, a
  service ends with its holder, as a shell tab does: when the holder crashes, at logout, and at
  the holder's own `GOODBYE{shutdown}`. A holder re-exec (an update) keeps its masters open, so it
  sends nothing. A program that closes every fd it inherited, or ignores `SIGHUP`, still outlives
  the holder; the orphan rule below covers it.

  After `execv` no service process names the core's versioned folder in its command line, so the
  collection of old core versions (polish `src/core/core_versions.odin:1-25`) is not held up by
  services.
- **Logs survive the core being away.** The program writes to the file directly, so a core
  crash, update or long absence loses nothing. The core rotates by copy-truncate (copy
  `current.log` to `.1`, truncate). `O_APPEND` writers continue at the new end. Rotation is
  checked each minute and at core start. While no core runs, a log can grow past its cap; the
  next core start rotates it. The core writes an exit line ("— exited 1 after 2 m").
- **Claiming after a core start** comes before the tab rules, and reads `services.json` only.
  `holder_adopt` matches each recorded instance against `WELCOME` on all four of `{holder
  instance, terminal id, pid, start_time}`: the instance must be this holder's (`WELCOME.instance`,
  since terminal ids repeat across holders, §2.3), the terminal must be listed with the recorded
  `pid`, and that pid's start time (`holder_pid_start`) must equal the recorded one. A matched
  terminal is marked claimed, so no tab can adopt it and `held_release_unclaimed` never sees it.
  Then the tab rules run as today. A matched service is `running` (health is re-checked). If it
  runs a hash that is no longer approved, a `replace` stop follows. A recorded instance of
  another holder instance is not claimed: it is `away` while that holder may still run (§4.3),
  and goes through the group cleanup (below) once it is proven gone. One whose terminal this
  holder no longer lists, or lists with a different pid or start time, goes through the group
  cleanup at once. A service
  terminal with no registry entry (deleted while the core was away) cannot be told from any other
  unclaimed terminal, so the tab rules keep it unseen, as today; deleting a service therefore
  stops it first (§4.3 `delete`).
- **One stop path, the core's, never the holder's `SIGNAL`.** The holder refuses `SIGNAL` once it
  has reaped the leader, while the group's other members may still run (§2.3). So the core
  signals the group itself, with `kill(-pgid, sig)`, after an identity check:
  1. **Identity, by the inherited run lock.** While the leader is the recorded process (its pid
     and start time **equal** to the record), the whole group is ours and is signalled with
     `kill(-pgid)`: no other session's process joins the group, and its id is not reused while
     the leader lives. Any process that holds the run lock is ours too, in the group or out of
     it: only `svc-run`'s descendants can hold it, so a child that left the group (`setsid`,
     `daemon(3)`) but kept the fd is provably the service's. The holders are found by
     `lock_pid_has_fd`: the lock file's device and inode **at fd 100** (`PROC_PIDFDVNODEINFO` on
     macOS, `/proc/<pid>/fd/100` on Linux; a process that merely opened the file, as `tail -f
     run.lock` would, has it at another fd and is never one), over the group's members and, while the
     lock is held, over this user's processes (`lock_pids`, the scan `lock_holder_find` uses), and
     signalled by pid, checked again just before each signal. A process that is neither the
     recorded leader nor a lock holder is never signalled. No time is compared anywhere. **The instance may still run** (no
     new start, no `Group_Gone`) while its leader is alive or its run lock is held, tested with a
     non-blocking `flock` on a close-on-exec fd of the core's, released at once; `Group_Gone`
     means the lock is free. A reboot frees every lock, so a record from before one is cleaned
     up at once and nothing of it is signalled. One rule (`svc_member_ours`, `svc_group_ours`,
     `svc_may_run`) serves the stop path, the cleanup, Stop All, the away and gone checks and the
     spawn's precondition (a held lock: the start fails, "an earlier instance still runs").
     So a Stop or Delete never stays in `stopping` because of a daemonized child that kept the
     fd: it is stopped too, and `Group_Gone` comes once the lock is free. **Accepted cost:** a
     process that closed the inherited fd and outlived its leader is never signalled. If it
     holds a declared port, the next start says "Port N is in use by X, pid M".
  2. `SIGTERM` to the group; wait up to 10 s for the group to empty (the leader's `EXITED`, then
     the group listing);
  3. `SIGKILL` to the group, after the identity check again.

  `mod_exec` already kills a group this way after checking the leader's start time (polish
  `mod_exec.odin:279`).
- **Group cleanup on every exit and before every start.** When the leader exits (an `EXITED`, or
  found dead), the core lists the group (Darwin:
  `proc_listpgrppids`; Linux: the `/proc/<pid>/stat` of each process), and kills each member
  that is ours (the identity rule above: once the leader is gone, those that hold the run lock,
  in the group or out of it).
  The same runs before each start, for the previous instance's group, and the start waits until
  the lock is free. When it can't finish because what keeps the lock is beyond the core's
  signals (a `sudo` or setuid child, another user's process, one past the scan), the card's note
  names it ("its run lock can't be freed: held by NAME (pid N)", `svc_lock_holder_note`) until
  the group is gone. **Delete** then refuses with that note and keeps the record, the folder and
  `run.lock` (a held lock is never unlinked, a record never dropped before its group is gone);
  a Delete while the service stops waits the same way (`deleted` false until the group is gone). So `cmd = "cd x && npm start"` can always be stopped and restarted, and never
  meets "port in use" from its own last run.
- **Stop All, everywhere a holder shuts down.** One function, `services_stop_all()`, runs the
  stop path for every service, in parallel and bounded to 12 s in all. It is called **before**
  `holder_shutdown()` at both sites: `serve_stop` (polish `src/coremain/serve.odin:367`) and the
  in-process window's quit (polish `src/main.odin:1066`). So the holder's pid-only `SIGHUP` and
  1 s wait (`holder.odin:982-995`) never decide a service's fate. It also runs at any quit while
  **Keep sessions running** is off.
- **Orphans.** A service process that outlived its holder (it closed or ignored the kept slave fd
  and its `SIGHUP`) still holds its port. At the next core start, a recorded instance whose
  holder is gone, and whose group still has a member that passes the identity check, is
  **ours**. The core runs the group cleanup, then starts the service again by policy. "Never
  signal what Deckhand did not start" holds because ownership is proven by the leader's pid and
  start time, or by the run lock the service inherited, not by port.
- **Port and owner check** (P3: macOS only), beside `page_listener_owned`, which stays as it is
  for **Open web page…**: `listener_owned_by_group(pgid, port)` asks whether any process in the
  group listens on `port`, on `127.0.0.1`, `::1`, `0.0.0.0` or `::`. On Darwin it uses
  `proc_listpgrppids` for the group's pids, then `PROC_PIDLISTFDS` sized by a first call (no
  1024 cap), and `PROC_PIDFDSOCKETINFO` for IPv4 and IPv6. The same scan tells "in use by another
  program" (with its name and pid) from "ours". It also finds a **wildcard bind**: the card then
  says, in amber, "Reachable from your network (listens on all addresses)".

  Linux comes later (`/proc/<pid>/fd` socket inodes matched with `/proc/net/tcp` and `tcp6`).
  Until then, on Linux, the check answers "unknown": the card offers no **Open ↗**, and a port in
  use shows only as the program's own exit.
- **Idle**: a new `Idle_Facts.service` (a service running, due, `waiting` or `away`) keeps the
  core up.
- **Keep sessions running off.** Services do not run (§4.1). There is no core-child backend: the
  holder is the only process keeper. Turning the setting off stops nothing at once; the next quit
  stops every service with `services_stop_all()`. The Services page shows a bar: "Services need
  Keep sessions running" with **Turn on…**, which opens Settings.

### 4.5 Reboot, quit and what survives what

**The login agent (P6, shared with M5).** A launchd agent with `RunAtLoad`, no `KeepAlive`, and
`LimitLoadToSessionType=Aqua`. It runs `deckhand-core-serve launch --login`, which runs today's
launcher (unique label, ready check) and exits. The core starts with no window, and exits again
if no service has `start=login` and no job has a schedule.

**What P3 does now so P6 does not change it.** The core can already start with no window (the
background core). `start = deckhand` means "when the core starts", window or not, so a core the
login agent starts later starts those services too. The first start after a core start waits for
the login environment probe (§4.3).

- **Mechanism: pending (C2 or C3).** S1 (§11) found that `SMAppService.agent` (C2) registers and
  runs from a self-signed build, but every update breaks it (the launch constraint pins the
  agent's cdhash). S1 therefore recommends **C3** for self-signed builds: a plist written to
  `~/Library/LaunchAgents`. C3 reverses a rule the code states today (`launchd_test.odin:6`: that
  folder is never written), so it needs **its own explicit approval**, which it does not have
  yet. It is decided before P6, not in P3.
- **A stable target.** The core lives in a versioned folder (`<data>/core/<version>-<sha12>/`,
  polish `core_versions.odin:6-9`) that a later update may remove. The plist names a stable path
  (`<data>/core/current/…`, the symlink an install switches), never a versioned one. Each core
  start rewrites the plist when its content differs, so a moved data folder or a changed launcher
  argument is picked up.
- **S1's limits.** S1 ran on macOS 27.2.1 only, with no real logout, login or reboot. P6's first
  step is therefore a real login test, and a real login after an update, before anything else in
  P6 is built (§6).
- **Off by default.** The first approval of a `start=login` service (or, under M5, a job
  schedule) asks: "Start Deckhand's background core when you log in? It runs N services and your
  scheduled jobs." The answers are **Turn On** and **Not Now**. With Not Now, those services
  start when Deckhand next opens.
- **Settings › Sessions & files › Start at login** (`set_login_agent`, `User_Here`) shows On, Off,
  Needs approval in System Settings, or Not available in this build.
- **Linux:** `systemctl --user enable deckhand-core`. Starting at boot without a login needs
  linger, which stays the user's choice.

**What survives what**

All of this assumes **Keep sessions running** is on; with it off, services do not run (§4.1).

| Event | Services |
|---|---|
| ⌘Q or closing the window | Keep running, supervised |
| Update (core handover, holder re-exec) | Keep running: same pid, no restart, no log gap. The holder's re-exec keeps the masters open, so no `SIGHUP` |
| Core crash | Keep running in the holder; the relaunched core claims them |
| Core crash-looping (the holder's supervisor gave up) | Keep running, **unsupervised** (no restarts, no rotation) until a core is back. The page says so when it reconnects |
| **Use previous core** (a core from before services existed) | Keep running, **unsupervised**. `tokens.json` holds no service entry, so that core loads it and adopts its tabs as usual. It does not know the service terminals: no tab lists them, so `held_release_unclaimed` keeps them unseen and it reports them as "kept sessions [that] weren't restored" (`holder_kept_text`). Its Stop All sends `GOODBYE{shutdown}`: the holder closes the masters and `SIGHUP`s each leader, and the kept slave fd makes the kernel hang it up too. A server that ignores `SIGHUP` becomes an orphan, which the next services-aware core reclaims (§4.4) |
| **Run sessions in a background core** off | The only supervisor is the window's process. ⌘Q (which then asks while sessions or services run) ends supervision; services keep running in the holder, unsupervised, until Deckhand opens again. **Quit and Stop All** stops them from that process (`services_stop_all()` before `holder_shutdown()`, polish `src/main.odin:1066`) |
| Holder crash or replacement | The masters close; each leader gets `SIGHUP` through its kept slave fd and usually ends. Members that outlive it, and servers that ignore `SIGHUP`, are orphans. Once the holder is proven gone (lost, and `holder_alive` says no: its pid runs nothing, or a process that is not the session holder that started then, by start time and executable; the one rule for automatic and manual recovery, the services' facts and the tabs), the core starts a new holder itself (**Recover automatically**: `holder_auto_tick` runs `holder_recover`, as the bar's Restart session holder does, toast "Session holder restarted"; a failed start is retried after 5 s, 30 s, 2 min, then every 10 min, never a loop), runs the group cleanup and restarts each service by policy. Tabs get what Restart session holder gives them |
| Holder not answering | `away`, also after `PONG_TIMEOUT`: nothing is started twice (§4.3), and the holder is never replaced automatically (its process still runs: only the user's Restart session holder on the bar stops it) |
| A record from before a restart of the Mac | Never signalled: its leader is gone (no process has its pid and start time) and its run lock is free (a reboot releases every lock), so no member is ours and its group cleanup ends at once; then its start policy applies. A process that took the group's id since does not hold the lock (§4.4 "Identity") |
| **Quit Deckhand and Stop All Sessions…** | **Stop**, with the core's stop path (Q1), in both stop sites. The dialog says "Stops 4 sessions and 2 services". They start again at the next core start per their start policy |
| Keep sessions running turned off | Nothing stops at once; no new start; the next quit stops them all |
| Logout, restart of the Mac | Stop: the holder ends with the login session, and each leader gets `SIGHUP` through its kept slave fd. A server that ignores it is ended by the reboot, or, after a logout alone, reclaimed as an orphan at the next core start. At login (P6): `start=login` services start through the login agent if it is on; `start=deckhand` ones when a core next starts |
| The core idles out | It cannot while a service runs, is due, `waiting` or `away` |
| A mod is disabled, quarantined, reverted or deleted (P5) | Its services stop and do not start again until it runs |
| The session that started a session-bound instance closes (P4) | That instance stops |
| A project is removed (P4) | Its services stop; their approvals are kept, disabled |
| Restart without mods (P5) | Mod services stop; others keep running |

### 4.6 Ownership and authority

Callers follow `Caller_Kind` (polish `src/core/commands.odin:1088-1098`). Following AGENTS.md,
the caller decides authority.

**P3 (approved, §12.2).** Two `who` values from the command table, plus two explicit refusals:

- **`.Anyone`** for `service_list`, `service_start`, `service_stop` and
  `service_restart`. `who_allows` (polish `command_table.odin:505-520`) then admits the local
  user, paired browsers, scripts, control callers (Atlas) and Deckhand itself. It refuses tab
  agents (`Panel`) and apps. Mods pass `who_allows` but are refused by the fail-closed command map
  (`mod_cap_for_command`, polish `mod_caller.odin:173`), which has no `service_*` entry until P5.
- **Refused from a hub and from job runs**, by a new case in `caller_may` beside the `Grant_*`
  one (polish `commands.odin:1337-1338`): `caller_from_hub(caller) || caller.job_run != 0`.
  `.Anyone` alone would admit both (a job run is a control caller).
- **`.User_Here`** for `service_save`, `service_delete` and `service_logs` (logs are Mac-only,
  the user's decision of 2026-12-18, §12.2). `who_allows` admits only `UI` and `Internal`;
  `caller_may` then refuses a hub (polish `commands.odin:1328`) and a paired browser, because
  neither is in `WEB_USER_HERE_OK` (`web_may_run`, polish `commands.odin:1120-1143`). So only the
  local user at the Mac saves or deletes a spec (saving is what approves it) or reads a log;
  `service_logs` refuses every other caller with "Logs are available on your Mac".

| Action | Phase | Local user (`ui`) | Paired browser | Hub | Script | Atlas (`control`) | Job run | Tab agent (`panel`) | Mod |
|---|---|---|---|---|---|---|---|---|---|
| `service_list` | P3 | all | all | refused | all | all | refused | refused in P3; its project's in P4 | refused in P3; its own in P5 (`service` cap) |
| `service_logs` | P3 | yes (Mac-only) | refused ("at your Mac") | refused | refused | refused | refused | refused | refused |
| `service_start`, `service_stop`, `service_restart` | P3 | all | all | refused | all | all | refused | refused in P3; its project's approved services, by name, in its own session, in P4 | refused in P3; its own in P5 |
| `service_save` (create or edit a user spec) | P3 | approved at once | refused ("At your Mac") | refused | refused | refused in P3; pending in P4 | refused | refused (writes a project spec file instead, P4) | refused (declared in its files, P5) |
| `service_delete` | P3 | yes; the page asks first | refused | refused | refused | refused | refused | refused | refused |
| `service_approve`, `service_reject` (B5) | P4 | yes (`User_Here`) | refused ("At your Mac") | refused | refused | refused | refused | refused | refused |
| `service_enable` (B6) | P4 | yes | to be decided in P4 | refused | to be decided in P4 | to be decided in P4 | refused | refused | refused |

In P3, Stop is how anyone allowed turns a service off: it sets `stopped_by_user`, and no start
policy applies until someone sends Start.

**P4 (pending approval).** Other callers' `service_save` gives a pending spec. Agents start
project services by name. B6's `who` is still open: revision 2 gave it `.User`, which refuses
Atlas, so "Atlas may disable" needs a check of its own. Whatever P4 picks, `Own_Session` alone
is not enough for B3's by-name form: it admits tab agents, mods, job runs and hubs, so P4 keeps
the explicit hub and job-run refusals and adds the own-project check.

**Agents start services by name, never by command line (P4).** This is how app tabs already work
(`new_app_tab` by name, own session, `command_table.odin:271`):

1. The agent writes `<project>/.deckhand/services/<name>.toml`, a file it could already write. It
   may also ask the user to.
2. It calls `service_start{project_id, name}`. If that spec's hash is approved, the service
   starts **session-bound** to the agent's session: it stops when the session closes, and the
   instance keeps no start policy of its own.
3. If the hash is not approved (a new file, or edited since approval), nothing runs. The user
   gets an approval card in the Inbox, and a bar in the agent's session: "pi wants to run
   `npm run dev` in pr-tools as a service (port 5173). **Allow** · **Not now**". **Allow** is
   `service_approve{id, hash}` by the local user. The start then goes ahead.
4. Project specs may not use `env` or `pass_env`, may only `restart = never | on-failure`, and
   only `start = manual`. The machine-wide limit of 16 session-bound instances applies.
5. The user may click **Keep running** on a session-bound instance. That is `service_approve{id,
   hash, keep:true}`: the spec is copied to a **user** service (`u/…`) with the user's chosen
   start policy, approved by that click, and owned by the user from then on.

Why not let agents start temporary services from a free command line? A tab agent's shell runs
inside its harness's permission and sandbox rules. A free `service_start{cmd}` would run outside
them, as the core, with no approval: an exec escape. By name, from a hashed file the local user
approved, it runs only what the user saw.

**Mods (P5).** A new capability, `service`, lets a mod declare services in `services/*.toml` and
start, stop, restart and read the logs of its own services. It does not grant `mod_exec`.
Because it runs programs, it is **gated exactly like `exec`**:
- it joins the every-dial check in `mod_host.odin:2093-2101`, so every new version waits for
  approval of the exact bytes on every Safety Dial setting, Free included;
- it joins `MOD_CAPS_RUN_CODE` (`mod_host.odin:2887`), so a granted agent edit of a user's
  service mod also waits;
- `mod_cap_warning` gives it an exec-strength warning in amber on the card, in the Inbox and in
  Settings: "Runs a program on this Mac in the background, also at login".

**Approvals (P4, P5).** A pending spec appears in the Atlas Inbox and rings the bell. Its card
shows:
- the resolved program path and arguments (or `cmd`), and the folder;
- the `env` names (values on **Show**, once `env` exists) and the `pass_env` names;
- ports, policies, owner and who proposed it;
- "Starts at login" when it does;
- "Program files are not pinned" when `argv` points into a folder that agents can write (a
  project or mod folder) and no `pin` covers it.

Every new version waits for approval on every dial. The ledger records each approval. In P3
there is no approval card: the local user's own save is the approval, and the save form shows
the same facts before **Save**.

### 4.7 Secrets, logs and privacy

- Deckhand stores **no secret values**. P3 has no `env` key, so a spec holds no literal values.
  Credentials come from `pass_env` (user and mod specs only) or from the program's own store (for
  example `gh auth`'s Keychain entry). When `env` arrives, its values sit in `service.toml`
  (0600), are never logged, never put in events or `get_state`, and are shown to the local UI
  only on **Show**.
- Logs: 0600 files, 10 MiB × 3 per service. **Mac-only in P3** (the user's decision of
  2026-12-18, §12.2): `service_logs` is `User_Here`, so only the local user at the Mac reads one,
  as raw bytes (whole lines, `since`/`next` raw byte offsets, at most 256 KiB). A paired browser,
  a phone, a hub, Atlas, scripts and job runs are refused ("Logs are available on your Mac"); the
  web and phone Services page shows status and controls but no log text, and no log text is in
  `get_state`, the `services` section or `service.changed` (a card's note holds only Deckhand's
  own words: a state, an exit code, a path, a port's owner by name and pid). Line-by-line
  redaction for other callers was tried and dropped: a torn or rotated line leaked fragments, and
  a secret set rebuilt from today's environment and spec missed past values. Agents reading logs
  (P4) and mods (P5) need their own decision.
- The command log has one line per start and exit, with the command redacted
  (`mod_exec_one_line`), and never the output.

### 4.8 How agents find and use services

In P3, Atlas and scripts use the commands directly (§4.6). Tab agents get them in P4:

- `service_list` and `service.changed` events (§4.9). An agent that started a dev server waits
  for `running` instead of sleeping.
- Tools in each agent's command mirror (B16): `integrations/pi/lib/commands.ts`, the Claude
  plugin's `deckhand service …`, Codex's MCP tools. They are `service_list`, `service_logs`,
  `service_start`, `service_stop` and `service_restart`.
- Their description: "To run a server beyond your turn, declare it in
  `.deckhand/services/<name>.toml` and call `service_start` with its name. The user approves it
  the first time and after each change. It stops when this session closes."
- `browser_open` on a service's `open` URL works as today, because the URL is loopback.

### 4.9 State, events and UI

**State.** The new section `services` reaches clients at two levels of detail:

- **UI clients** (the window replica and paired browsers) get every field: id, name, description,
  owner, status, health, ports, open, pid, started_at, restarts, last exit, hash, `changed`,
  `stopped_by_user`, start, restart, wildcard, and whether services can run (Keep sessions
  running). P4 adds pending_hash, enabled and session.
- **`get_state`** (agents, Atlas, mods with `read_state`) gets only id, owner, status, health,
  ports, open, restarts and last exit (P4 adds session). `name` is included, one line and marked
  as data. The description and the spec are left out, as mod panels are kept out
  (prompt-injection isolation).
- The machine mirror does not carry the section in P3 (§4.11).

`service_list{id}` gives an allowed caller the spec (with `env` values hidden once `env`
exists).

**Events.** `service.changed{id, status, health, restarts, last_exit}` (with `read_state`).

**UI**

- **Services** in the Bridge navigation, under **Mods** (A1). Its badge shows the number running,
  and a red dot when one has failed.
- **The Services page** (left tab `services`): the same centred grid, this Mac's services only,
  ordered failed, `away`, unhealthy, `waiting`, running, stopped (and pending, from P4).

```
┌──────────────────────────────────────────────┐
│ ● Running   PR dashboard              :8787  │
│ m/pr-dash/server · mod PR Dashboard          │
│ up 3 d · 2 restarts · last exit 1 (Dec 14)   │
│ [Open ↗] [Logs] [Restart] [Stop]          ⋯  │
└──────────────────────────────────────────────┘
```

- **Logs** open a drawer that follows the file while it is open, at the Mac only (on the web or
  a phone **Logs** says "at your Mac", and an open drawer says "Logs are available on your Mac."):
  the window reads its end once a second (`service_logs{id}`: the last 64 KiB, whole lines) and
  publishes the reply to the `service_log` view only when its `(next, log)` changed, the tick's
  only state; the drawer shows the last reply's text as it is and keeps nothing, so a UI reload
  (a theme change) or a rotation shows the log as it is. It offers **Pause**, **Copy**, **Reveal log file** and search. Which service's drawer
  is open is `view.page_detail{page:"services", id}`.
- **Changed** cards (P3) say "changed: review" when the spec file no longer matches its approved
  hash. **Review…** opens the save form with the file's current text; **Save** approves it.
  On the web it shows "At your Mac".
- **Keep sessions running off**: a bar, "Services need Keep sessions running", with **Turn on…**
  (it opens Settings); Start buttons are disabled.
- **Pending** cards (P4) show the approval card with **Approve** and **Reject…**; on the web they
  show "At your Mac".
- **Session-bound** cards (P4) say "Started by pi in <session> · stops when it closes" and offer
  **Keep running…**.
- **Empty page**: "No services. A service keeps a program like a local web server running, even
  after a restart of your Mac." **New service…** opens a form that fills a `service.toml` through
  `service_save`. On the web, **New service…**, **Review…** and **Delete** show "At your Mac".
- **The Inspector** (later, P7): a session's **Background** section lists its project's services.

### 4.10 Relation to other things that run

| Thing | Lifetime | Relation |
|---|---|---|
| Shell tab | Its tab | Unchanged |
| pi background shell | The agent's turn | Agents are told to declare a project service when a server must outlive the turn |
| App tab (`apps.json`) | The window | Unchanged; the same "by name" model |
| Job | One bounded run | A job may list services, not start them |
| Dry Dock | A workspace | A dock is a project: its services are project services |
| `mod_exec` | ≤ 24 h, ends on update | Unchanged, for short commands |

### 4.11 Other machines

Each core supervises its own services. P3 neither lists nor controls another machine's services:
every `service_*` command is refused from a hub (§4.6), and the machine mirror does not carry
the `services` section. A later phase may list them on the Services page under the machine's
name, through the machine mirror (as `machine_jobs` does), with status only. Control and
**Open ↗** through **Open web page…** (`machine_page.odin`) come after that.

### 4.12 Worked example: the user's PR dashboard mod

Today (we assume `deck.exec` from `init.lua`): the server dies after at most 24 h, on every
update, on Stop All, at reboot and when the mod reloads. After a crash it is reaped and the mod
starts paused. Its output arrives only when it ends.

After P5 and P6, and once the deferred `pin` key exists (without it, drop the `pin` line and
edits to `server/index.js` are not detected):

```
<data dir>/mods/pr-dash/
  mod.toml
  init.lua               -- optional: a panel with PR counts, a "Sync now" action
  services/server.toml
  server/…               -- the existing server code
```

```toml
# mod.toml
id = "pr-dash"
version = "2.0.0"
api = 1
name = "PR Dashboard"
description = "Serves a GitHub PR dashboard on localhost:8787."
capabilities = ["display", "service"]
icon = "git"
open = "service:server"
```

```toml
# services/server.toml
name = "PR dashboard server"
argv = ["node", "server/index.js", "--port", "8787"]
cwd = "."
pass_env = ["GH_TOKEN"]
ports = [8787]
open = "http://127.0.0.1:8787/"
health = "tcp:8787"
restart = "on-failure"
start = "login"
pin = ["server/index.js"]
```

Approving the mod shows one card: its capabilities, the exec-strength service warning, and the
spec with `node` resolved to `/opt/homebrew/bin/node`. Deckhand then asks once to turn on
**Start at login**. Clicking the card opens the dashboard beside the user's work, labelled
"Opened by mod PR Dashboard". The server keeps running through updates and window closes, comes
back after a reboot, and restarts with backoff when it crashes. Editing `server/index.js` makes
the mod *changed outside Deckhand*; the approved version keeps running until the user approves
the new one. We ship this as `examples/mods/pr-dashboard/` with a small Python stand-in server.

---

## 5. API changes

Status column: **approved** (A-series on 2026-12-17, §10; the P3 items on 2026-12-18, §12.2) or
**pending** (needs the user's approval before its phase is built). `who` is the command table's
value; "+ refusals" means the explicit `caller_may` case of §4.6 (hub and job runs refused).

| # | Change | Kind | `who` | Phase | Status |
|---|---|---|---|---|---|
| A1 | `Left_Tab` gains `mods` and `services` (the left-nav **Services** tab) | state and command enum, grow-only (`released-v1.json`) | `set_left_tab`'s, `.Anyone` (unchanged) | P1, P3 | approved (`mods` is in polish already, `command_table.odin:191`) |
| A2 | `set_page_detail{page, id}`; state `view.page_detail` | command and view state | `.Anyone` (polish `command_table.odin:447`) | P1 | approved |
| A3 | `mod.toml` keys `icon` and `open` (`details`, `action:`, `service:`, `url:`) | mod manifest | | P2 | approved |
| A4 | `mod_open{mod_id}`; added to `MOD_DENIED_COMMANDS` | command | `.User` | P2 | approved |
| A5 | `Atlas_Wire_Mod` gains `icon`, `open` (P2) and `services` (P5) | window wire | | P2, P5 | approved (P2 part) |
| A6 | A native origin label "Opened by mod <name>" on browser tabs a card opened | tab record, UI | | P2 | approved |
| B1 | `service_list{id?}`: this Mac's services; with `id`, its spec | command (query) | `.Anyone` + refusals | P3 | approved |
| B2 | `service_logs{id, since?, max_bytes?}`: raw bytes for the local user at the Mac, ≤ 256 KiB; Mac-only (2026-12-18, §12.2) | command (query) | `.User_Here` | P3 | approved |
| B3 | `service_start`, `service_stop`, `service_restart` `{id}` | commands | `.Anyone` + refusals | P3 | approved |
| B3' | The same commands by `{project_id, name}`, for tab agents in their own session | commands | to be decided in P4 (not plain `Own_Session`, §4.6) | P4 | pending |
| B4 | `service_save{id?, toml}`: creates or edits a user spec, approved by the save | command | `.User_Here` | P3 | approved |
| B4' | `service_save` from other callers gives a pending spec | command | to be decided in P4 | P4 | pending |
| B5 | `service_approve{id, hash, keep?}`, `service_reject{id}` | commands | `.User_Here` | P4 | pending |
| B6 | `service_enable{id, enabled}` (P3 uses `stopped_by_user` instead) | command | to be decided in P4 (§4.6) | P4 | pending |
| B7 | `service_delete{id}`; the page asks first | command | `.User_Here` | P3 | approved |
| B8 | State section `services`, at two levels of detail (§4.9) | state | | P3 | approved |
| B9 | Event `service.changed{id, status, health, restarts, last_exit}` | event | | P3 | approved |
| B10 | `Idle_Facts.service` | internal | | P3 | (internal) |
| B11 | `<data dir>/services.json` (instances as `{holder_instance, terminal, pid, pgid, start_time, hash}`) and `<data dir>/services/<name>/` (spec, logs). **No `tokens.json` change** | persisted files, grow-only | | P3 | approved |
| B12 | `deckhand-core-serve svc-run`, which keeps one PTY slave fd open (§4.4) | binary | | P3 | approved |
| B13 | `listener_owned_by_group(pgid, port)`: macOS, IPv4 and IPv6, wildcard; beside `page_listener_owned`, which is unchanged. Linux later | internal | | P3 | approved |
| B14 | Stop All stops services first (`services_stop_all()` before `holder_shutdown()`), at both sites: `serve.odin:367` and `main.odin:1066` (polish) | quit behaviour | | P3 | approved |
| B15 | Project spec files `<project>/.deckhand/services/<name>.toml` (approved by hash; `env`/`pass_env` refused; `start=manual`; `restart` never or on-failure); pending specs; Inbox cards and the Allow bar | project file, UI | | P4 | pending |
| B16 | Integration tools: `service_list`, `service_logs`, `service_start`, `service_stop`, `service_restart` | integrations | | P4 | pending |
| B17 | `Mod_Cap.Service` (`service`), gated like `exec` (every dial, `MOD_CAPS_RUN_CODE`, card warning) | capability | | P5 | pending |
| B18 | Mod hash gains the optional `services` segment (spec hashes, so pinned-file digests and resolved `argv[0]`) | mod approval | | P5 | pending |
| C1 | `set_login_agent{on}`; state `settings.login_agent {on, status}`; spec key `start = login` | command, state, spec key | `.User_Here` | P6 | pending |
| C2 | `deckhand-core-serve launch --login`; an `SMAppService` agent plist in the bundle | install | | P6 | pending |
| C3 | Write and remove a plist in `~/Library/LaunchAgents`, with a stable target rewritten at each core start (reverses `launchd_test.odin:6`). S1 recommends it for self-signed builds (§11) | install policy | | P6 | **pending: needs its own approval** |
| — | **Holder wire, `src/holder`, `src/trust`: no change. No `HOLDER_REV` bump.** | — | | — | — |

---

## 6. Phases

Each phase ships on its own; Mods first. Each runs `./build.sh test` and `./build.sh scenes
--changed` (and `cd web && npm run check` when `web/` changes), and updates GUIDE.md in the same
branch. No scene starts a real pi, Claude or Codex: services in scenes are a stand-in HTTP server
(`python3 -m http.server` or a small script under `tests/`).

**P1. Mods page (S).** Navigation entry and badge, left tab `mods`, `deckhand.mods`, the shared
`deckhand.mod_detail`, `set_page_detail`, the Settings list replaced by a link, **Show mods**.
- Tests:
  - Status mapping swept over `Mod_Status` × hold × paused × master switch, against a table.
  - Badge = the cards in **Needs you**, swept over the same domain. This would have caught the
    `mod_pending_count_fast` mismatch.
  - Metamorphic: card count = `mod_list` count; **All** is the identity; **Needs you** is a
    subset; the order is invariant under input permutation.
  - `layout_audit` at 4 widths and the phone profile; web authority for the toggle.
  - Scene `mods-page.txt`: approve from a card, toggle another, a details drawer restored after a
    window reconnect.

**P2. Card clicks (S).** `icon`, `open`, `mod_open`, origin labels.
- Tests:
  - A sweep of ~2,000 generated `open` values (schemes, hosts, ports, userinfo, IPv6, encodings,
    lengths) against a small reference predicate.
  - Golden: existing mods' hashes are unchanged.
  - `authority_matrix_test` gains `mod_open` for every `Caller_Kind`.
  - A pending or drifted manifest never changes the target; shown with a deliberate fault (read
    the candidate).
  - The origin label survives a 302 to another host and later navigations.
  - Scene `mods-open.txt`.

**S1. Spike: the login agent (1–2 days; before P3).** Register an `SMAppService.agent` from a
self-signed build on macOS 14, 15 and 26. Record the prompts, Login Items, the status after a
reboot, `launchctl print`, and moving the app. The result decides C2 versus C3 and is folded into
§4.5 before P3 starts, so P3's process model does not have to change later. Done: results and
recommendation in §11. It ran on macOS 27.2.1 only, with no real login (§4.5).

**P3. Services core, user services (M–L). API approved (§12.2).** Built on macOS; on Linux the
port check answers "unknown" (§4.4).

- Scope:
  - `services.odin`: the parser (P3 keys only, §4.2), the spec hash, the state machine with
    `waiting` and the flags, and `services_check()`.
  - `services_run.odin`: spawn through `svc-run`; logs and rotation; the claim on
    `services.json` before the tab rules; the one stop path (direct, identity-checked group
    signals); the group cleanup on every exit and before every start; orphan reclaim; the TCP
    health worker.
  - `svc-run`, with the kept slave fd.
  - `listener_owned_by_group` (Darwin), beside `page_listener_owned`; the wildcard warning.
  - `services_stop_all()` at both Stop All sites, and at a quit with Keep sessions running off.
  - B1–B4, B7–B14 and A1's `services`: the Services page, the logs drawer, the save form, the
    "changed: review" card, the Keep sessions bar, the Stop All dialog's count.
  - Services need Keep sessions running; there is no core-child backend.
- Not in P3: B3', B4', B5, B6, pending specs, Inbox cards, the Allow bar, agents' tools (P4);
  mod services (P5); `start = login` and the login agent (P6); the `env`, `pin` and
  `start_timeout_s` keys; the slow-failure bell; the 512 MiB cap across services; listing other
  machines' services; the daemonize scene.
- `services_check()` runs after every command in tests and scenes. Invariants:
  1. **Per id, at most one live group**, and no member of an earlier instance's group is alive
     once a new instance has started (the group cleanup ran).
  2. **A process starts only from an approved hash**: the hash of the bytes the spawn parsed
     equals the approved hash. A live instance whose hash is no longer the approved one is in
     `stopping` (intent `replace`, `delete` or `stop`) or `away`.
  3. **Each timer belongs to its state**: the backoff timer only in `backoff`, the start timeout
     only in `starting`, the kill timer only in `stopping`, the health timer only in `starting`,
     `running` or `unhealthy`. No other state has a timer.
  4. `stopped_by_user` means no timer that leads to a start, and no due start.
  5. No spawn while `away`, and none while no holder is attached (`waiting` instead).
  6. Declared ports are unique among saved specs.
  7. The limit in §4.2 holds (32 per machine).
  8. Each recorded instance is claimed (its holder instance, terminal, pid and start time all
     match `WELCOME`), `away`, or proven dead with its group cleaned up.
- Exhaustive: 2 services that try to share a port, every sequence to depth 4 over {start, stop, **stop
  during stopping**, restart, exit 0, exit 1, **leader exits while a member keeps the port**,
  health fail, start timeout, timer, core restart, **holder not answering**, **holder still not
  answering after `PONG_TIMEOUT`**, holder gone, holder attaches, save a new spec, edit the spec
  file on disk, delete, Stop All}. After each step: `services_check()` and a reference twin. Count
  the "sometimes" branches and require each above zero: backoff, crash loop, port refusal, claim,
  claim refused for another holder instance, orphan reclaim, group cleanup kills a member, stop
  beating restart, `away` held past `PONG_TIMEOUT`, `waiting` then started, changed: review.
- Authority: `authority_matrix_test` gains the P3 commands for every `Caller_Kind`, plus a hub
  caller, a paired browser and a job run (§4.6's P3 rows as the table). A deliberate fault (the
  hub and job-run case removed) must fail it.
- **Formal (AGENTS.md rule 7):** `tests/formal/quint/service_supervisor.qnt` (~200 lines). It
  models core crash and handover, the claim (with holder instances), stop-intent races, a save
  while the core is away, holder away versus gone, and the group outliving its leader.
  Invariants: no double start; stop wins; an unapproved hash never starts; no start while a
  member of the previous group lives. ITF traces are replayed against the real transition
  function in `src/core/formal_itf_replay_test.odin`, with negative-control mutants. The model has
  **no "older core" actor**, because no trace of it could be replayed against real code. Its
  property is bound to real code by two unit tests instead:
  - `held_release_unclaimed` keeps a terminal that is running and that no tab listed (so an older
    core keeps a service unseen), and a negative control shows the test fails if it hung it up;
  - a `tokens.json` written while services run holds only the six released kinds and loads in
    `tokens_load` (a golden file in the released format, plus a check that no writer emits
    another kind).
- Scenes (each turns Keep sessions running on first, since test mode starts with it off; the
  server is a stand-in, §6 intro):
  - `services-basic.txt`: start, health, crash loop, port in use, logs, rotation.
  - `services-group.txt`: a `cmd` whose shell starts the stand-in server in the background and
    exits, so the leader is gone while the server keeps the port in its group. Stop and restart
    work, with no "port in use".
  - `services-handover.txt`: `kill -9` the core, then an update. Same pid, no second start, no
    log gap.
  - `services-stopall.txt`: a stand-in server that **ignores `SIGHUP` and `SIGTERM`** is killed by
    the group `SIGKILL` within the bound. Run twice: with the background core, and with **Run
    sessions in a background core** off (the in-process window's stop site).
  - `services-orphan.txt`: kill the holder, once with a `SIGHUP`-ignoring server (the next core
    stops the orphan, frees the port and starts the service again) and once with a plain server
    (it ends with the holder, through the kept slave fd; the next core starts it again).
  - `services-holder-away.txt`: a stalled holder gives `away`, still `away` after
    `PONG_TIMEOUT`, and no second instance.
- Docs: GUIDE "Services" and the survival table in "How Deckhand runs"; PERSISTENCE.md;
  PROTOCOL.md; DEVELOPING source map.
- Risk: logs grow past their cap while no core runs (stated in GUIDE).

**P4. Project services and agents (M). API pending.** B3' by name, B4', B5, B6, B15 (project
specs, pending specs, the Allow bar, Inbox cards), session-bound instances, **Keep running**,
B16, tool descriptions. The `who` of B3', B4' and B6 is decided here (§4.6).
- Tests:
  - The authority matrix over every caller for every `service_*` command, P4's rows added to
    P3's (§4.6).
  - A tab agent's start of an unapproved or edited spec runs nothing and leaves state unchanged
    except the pending card.
  - Project specs with `env`, `pass_env`, `start≠manual` or `restart=always` are refused.
  - Session-bound instances stop with their session (a third object in the exhaustive test).
  - The 16-instance machine limit.
  - A scene with a control caller standing in for an agent.
- Docs: GUIDE, ATLAS.md (Inbox), HARNESSES.md (tools).

**P5. Mod services and the example (M). API pending.** B17, B18, `open = "service:…"`,
`examples/mods/pr-dashboard/`.
- Tests:
  - Hash golden for mods without `services/`.
  - An edit to a spec or a pinned file is `Out_Of_Band`; the approved version keeps running.
  - `service` waits for approval on Free (fails if the gate is left at `.Exec` only).
  - A granted edit of a service mod waits (`MOD_CAPS_RUN_CODE`).
  - Mod lifecycle × service state, exhaustively.
  - The group owner check for `service:` opens.
- Docs: GUIDE "Mods and capabilities", the example's README.

**P6. Start at login (M; also M5's login agent). API pending; C3 needs its own approval.** C1,
C2 or C3, `start = login`, the first-time prompt, Linux `enable`.
- **First step, before anything else is built:** a real login test with the chosen mechanism,
  and a real login after an update, on a real Mac. S1 never logged out or rebooted (§11).
- Tests:
  - A plist content unit test, including the stable target (§4.5).
  - `launch --login` in test mode exits with only manual services and starts `start=login` ones.
  - The first start waits for the login environment.
  - A **manual release checklist**: a real logout and login, and a real reboot, on macOS 14, 15
    and 26. Check the services back, the Login Items entry, and that turning it off in System
    Settings is reflected (stops the agent, shows in `settings.login_agent`, and is not undone by
    the next update). S1 could not verify the switch-off (§11). The login-time check also covers
    whether an update leaves the plist agent startable (§11).
- Docs: GUIDE, ROADMAP (M5 row), PERSISTENCE.

**P7. Later, each on its own.** Deferred spec keys (`env`, `pin`, `start_timeout_s`, `nice`,
`max_memory_mb`, `stop_signal`, `log_max_mb`, HTTP health), `accent`, the slow-failure bell, the
512 MiB cap across services, the Linux port check, the daemonize scene, listing and then
controlling other machines' services, Inspector rows, **Run as service…** from a shell tab,
**Attach in a tab**.

---

## 7. Open questions for the user

Settled in review and reflected above (§9), unless the user says otherwise: agents start
services by name from approved project declarations, with no `pass_env` (was Q4 and Q12); other
machines' services are list-only in v1 (was Q10; revision 3 defers even the list, §4.11); external
URLs on cards are out of scope (was Q6). Q1, Q2 and Q13 are decided (§10, §12).

| # | Question | Recommendation |
|---|---|---|
| Q1 | Should **Quit Deckhand and Stop All Sessions…** also stop services? | **Yes**, with the core's stop path at both Stop All sites (§4.4), and the dialog lists them. They come back at the next core start per their start policy |
| Q2 | Should services run as holder-kept processes with policy in the core (A), or under a new helper process (B)? | **A**: no holder change, and it reuses the tested crash and update paths |
| Q3 | Which login-agent mechanism? | S1 found that SMAppService breaks on every update of a self-signed build (§11), so **C3** (a `~/Library/LaunchAgents` plist with a stable target). C3 still needs its own approval, before P6. Either way off by default and shared with M5 |
| Q5 | Should mod services need a new `service` capability, or reuse `exec`? | **A new `service` capability**, gated exactly like `exec`. A fixed, approved command is narrower than "run any command" |
| Q7 | Where does **Open ↗** put the browser tab? | The session on screen, else the last of this Mac's you looked at, else a new chat (the **Open web page…** rule) |
| Q8 | Keep the mods list in Settings too? | **No**: Settings keeps the switches and links to the Mods page |
| Q9 | Should `pin` be required when a program lives in an agent-writable folder? | **Optional, with a warning** on the approval card; revisit after P5. (`pin` itself is deferred from P3; P3's user specs are saved only at the Mac) |
| Q11 | The name | **Services** |
| Q13 | When an agent starts an unapproved project service, ask with a bar in its session as well as the Inbox? | **Yes**, the user is usually looking at that session |

---

## 8. Alternatives considered and rejected

- **Temporary services from a free command line, no approval.** This was revision 1. A tab
  agent's shell runs inside its harness's permissions and sandbox, and a core-run command would
  escape both. Replaced by start-by-name from approved project specs.
- **First start per session asks, with a free command line.** Better than no approval, but the
  approval would cover a string the agent can vary each session, and nothing is pinned. A
  declared, hashed file gives the same flow with an exact, reviewable spec.
- **A LaunchAgent per service.** One Background Items notice per service, orphans after
  uninstall, secrets in plists, no health or port checks, a separate Linux design. Kept only as
  the fallback for the single login agent (C3).
- **A new supervisor process.** It would repeat the holder's trust, upgrade and wire work.
- **Policy in the holder.** It breaks "no policy", needs a `HOLDER_REV` bump per tweak, and a bug
  there ends every session.
- **Output through the PTY.** A TTY changes how servers behave (colours, prompts, buffering). With
  no core attached the output would be cut to the holder's 1 MiB tail. A file written directly
  has neither problem.
- **Core children adopted with kqueue.** It rebuilds the holder's adoption and leaves services
  "degraded" after every core restart.
- **A core-child backend when Keep sessions running is off** (revision 2). A second process model
  with different survival rules, for a setting most users keep on. Dropped in revision 3: services
  need the holder (§4.1).
- **A `kind:"service"` entry in `tokens.json`** (revision 2). A released core refuses the whole
  file on an unknown kind, so **Use previous core** would hang up every agent tab (§2.3, §12).
  The claim reads `services.json` and checks the live process instead.
- **Stopping through the holder's `SIGNAL{pgroup}`.** The holder refuses it once the leader is
  reaped, so a group whose leader exited could be neither stopped nor reclaimed (§12).
- **Longer `mod_exec` timeouts.** No restart policy or live logs, and it hands `exec` to a mod
  that needs one fixed command.
- **Docker or Compose.** A heavy dependency; users may make Docker a service's command.
- **A mod's own page inside the Mods page, and `panel:` targets.** Cut in review (§9) to keep v1
  small; a mod already has panels, actions and its service's page.
- **Leaving mods in Settings.** The user looked and did not find them.

---

## 9. Review

Revision 2 follows a review of revision 1 (`5207ff9e`). The verdict was approve-with-changes.
Each finding was checked against the cited code before it was changed. This section records
revision 2 as it was; revision 3 changed some of it again (the `tokens.json` claim, the stop
path through the holder, the core-child backend), see §12.

- **Temporary services** were unapproved arbitrary exec for tab agents, outside their harness
  sandbox (`command_table.odin:503`). Agents now start services **by name** from project specs
  approved by hash, with no `env` or `pass_env`, `start=manual`, `restart` limited to never or
  on-failure, and a machine-wide limit (§4.6).
- **The `service` capability** would have auto-loaded on Free. It is now gated like `exec` in
  both places (`mod_host.odin:2093-2101`, `:2887`). Pinned-file digests and the resolved
  `argv[0]` are now inside the mod hash, which makes B18 and the P5 drift test agree (§4.2).
- **Stop All and holder loss.** The holder's `shutdown` sends `SIGHUP` to the pid only and waits
  1 s (`holder.odin:982-995`). The core now runs the group stop sequence before
  `GOODBYE{shutdown}`, and records `{pid, pgid, start_time}` per instance so it can reclaim
  orphans (§4.4).
- **The listener check** covered one pid, 1024 fds, IPv4 only and Darwin only. It is replaced by
  `listener_owned_by_group`, which covers the process group, IPv4 and IPv6, wildcard binds and
  Linux. The network-reachable warning moved to P3.
- **Logs** now go to a file through `svc-run` (`O_APPEND`, stdin `/dev/null`), rotated by
  copy-truncate. The PTY is only a handle. This corrects the wrong failure mode revision 1
  described and the effect of a TTY on servers.
- **Claim, Use previous core, and background core off.** The core now claims service terminals
  before the tab rules. Two rows were added to the survival table. The Quint model gains a core
  that does not know services.
- **The state machine** now has stop intents, `start_timeout_s` with health checks during
  `starting`, a bell for slow failures, the `away` state (never restart while the holder may
  hold the process), start errors that back off, and `argv[0]` resolved and hashed at approval.
- **Trimmed:** `nice`, `max_memory_mb`, `stop_signal`, `log_max_mb`, HTTP health and `accent`
  are deferred. `panel:` and `page` card targets and the `mods.page` slot are cut. The old
  `service_save`/`service_propose` pair merged into one `service_save` whose result depends on
  the caller, and `service_keep` into `service_approve{keep}`. The core view state
  `view.page_detail` was added. §3.3 and §4.9 now say who sees what.
- **Loopback-only** is not a security control: a page can redirect, and `network` mods can open
  any URL. The real control is the persistent origin label, and the phishing rationale was
  dropped (§3.4, §3.5).
- **The badge source** was wrong: `mod_pending_count_fast` leaves out quarantined and error. The
  badge now counts from `atlas.mods` statuses.
- **S1** now runs before P3. The LaunchAgents fallback is its own approval item (C3). New tests:
  orphan reclaim, Stop All against a server that ignores `SIGHUP`, a real logout and reboot
  checklist, and "stop during stopping" and "holder not answering" in the depth-4 sweep.

## 10. Decisions (2026-12-17)

The user approved, after the Fable 5.2 review and the revision in §9:

- **Mods page (P1) and card clicks (P2):** approved, including API items A1–A6. Built after the
  polish v2 work lands.
- **Services design:** approved as revised. Spike S1 (SMAppService for self-signed builds) runs
  first; each later phase's API (B-series, C-series) is built phase by phase.
- **Q1 Stop All:** stops services too (core stop sequence first; the confirm dialog lists them).
- **Q13 Allow prompt:** an Allow bar in the agent's session and an Inbox card.
- The other open questions keep their recommendations unless the user overrules them.

P3's API was approved on 2026-12-18 (§12.2).

## 11. Spike S1 results (2026-12-17)

**Setup.** A standalone test app (`dev.deckhand.spike.s1`, never Deckhand's bundle id or labels),
signed like Deckhand: `codesign --force --sign "Deckhand Self-Signed"`, no hardened runtime, not
notarized, `TeamIdentifier=not set`. Its agent plist in `Contents/Library/LaunchAgents` is shaped
as in §4.5: `BundleProgram`, `RunAtLoad`, `LimitLoadToSessionType=Aqua`, no `KeepAlive`. The
agent appends one line to a log and exits. Tested on **macOS 27.2.1 only**; 14, 15 and 26 were
not available. There was no logout or reboot, so a real launch at login was not tested.

**SMAppService works with a self-signed build, but every update breaks it.**

| Step | Result |
|---|---|
| A1 `SMAppService.agent(…).register()` | Status `notFound(3)` → `enabled(1)`. launchd: `type = Submitted`, `managed_by = com.apple.xpc.ServiceManagement`, `properties = … has LWCR`. `RunAtLoad` ran it (ppid 1) |
| A2 `launchctl kickstart` | Runs |
| Switch-off in System Settings | **Not verified** (the user declined further admin prompts). One attempt never reached BTM: status stayed `enabled`, kickstart still ran, and no disable was logged |
| A3 re-sign the same binary with the same identity | Same cdhash (the signing time is outside the code directory); runs |
| A5 update in place (`install.sh`'s rename swap; agent binary changed) | **Fails**: `spawn failed`, `OS_REASON_CODESIGNING`, "Launch Constraint Violation (Constraint not matched)", `needs LWCR update`. Status still says `enabled(1)` |
| A6 re-sign ad hoc | Fails the same way |
| A7 move the app | Fails: `EX_CONFIG` and `penalty box`. A plain `launchctl kickstart` then blocked for more than 120 s |
| Repair | `register()` while enabled is not enough: the submitted job keeps the old bundle version. `unregister()` + `register()` alone is not enough either: unregister keeps the BTM item and its stale pin. What worked, three times: a second spawn attempt after the failure (BTM logs "Requesting repair LWCR update" and rebuilds the item under a new UUID), **then** `unregister()` + `register()`. After a move, `unregister()` + `register()` from the new path is enough |
| B `SMAppService.mainApp` | `notRegistered(0)` → `enabled(1)`: the app's BTM record (Open at Login) is enabled. `unregister()` → `notRegistered(0)` |
| C1 a plist in `~/Library/LaunchAgents` + `launchctl bootstrap gui/$UID` | BTM records a "legacy agent" **as soon as the file is written** (before bootstrap), marked notified. The launchd job has **no LWCR** (`properties = runatload \| inferred program`). It survives a changed binary, an ad hoc re-sign, and bootout + bootstrap |

**Why updates break it.** launchd attaches a launch constraint (LWCR) to the SMAppService job.
amfid reports the self-signed binary as "adhoc signed or signed by an unknown certificate chain",
so there is no Team ID to pin and the constraint pins the agent's **cdhash**. Every Deckhand update
changes the cdhash of the binary the agent runs. The repair above relies on undocumented daemon
behaviour (log lines from `backgroundtaskmanagementd`, `smd` and `launchd`), not on API. A
penalty-boxed job makes `launchctl kickstart` block, so Deckhand must never call it synchronously.

**What the user sees.** BTM names an SMAppService agent by its executable's file name
(`spike-agent` here; `deckhand-core-serve` for Deckhand), under a parent app record named after
the bundle ("Deckhand Spike S1"), with `Developer Name: (null)`. The legacy plist item is also
named after its executable. Both paths create a Background Items record and a notification; the
plist path does so as soon as the file is written. Each SMAppService repair creates a new BTM item,
so it can show the notice again.

**Lesson.** On this system, `sfltool dumpbtm` asks for an administrator's approval on every run.
The spike ran it about 12 times before this was noticed, and each run interrupted the user. Never
use `sfltool` in automation or tests. Use `SMAppService.status`, `launchctl print`/`list`, the
plist file and the agent's own output.

**Cleanup.** The agent and `mainApp` are unregistered (status `notRegistered(0)`).
`dev.deckhand.spike.s1.fallback` is booted out and its plist deleted. `launchctl print` finds
neither label (exit 113), no spike process runs, and the app bundles are deleted. BTM may keep
showing the records until it prunes them. To confirm, look in System Settings › General ›
Login Items & Extensions › Allow in the Background for **"Deckhand Spike S1"** and for
**"spike-agent"** (there may be two: the SMAppService one and the `~/Library/LaunchAgents` one).
Under Open at Login, look for **"Deckhand Spike S1"**. None of them should be there, or they should
go once BTM prunes them.

**Recommendation (Q3: C2 or C3).** For self-signed builds, use **C3**: the `~/Library/LaunchAgents`
plist, loaded with `launchctl bootstrap`, and removed with `bootout` and a delete when turned off.
It stays off by default and needs one approval. C2 would leave the login agent silently broken
after every update, with `status` still `enabled`, until Deckhand next opened and ran an
undocumented repair, and each repair is a new Background Items notice. Revisit C2 for a Developer
ID build, where the constraint can pin the Team ID (expected, not tested). Still open, for P6's
manual checklist: whether BTM's own record for the plist (`have LWCR=true` in `smd`'s log) is
enforced when launchd loads it at a real login after an update, and a real switch-off in System
Settings.

**What this changes in the plan (revision 3).** S1 settles nothing by itself: C3 still needs the
user's own approval, and is marked pending for P6 (§5). Because S1 ran on one macOS version and
never logged in for real, P6 starts with a real login test, and a real login after an update
(§6). The plist names a stable target that each core start rewrites, since the core lives in a
versioned folder (§4.5).

## 12. Re-review (Fable 5.2, 2026-12-18) and decisions

### 12.1 Findings and how revision 3 resolves them

Fable re-reviewed revision 2 at 85f116fd. The verdict was approve-with-changes. Each finding was
checked against the code (polish and main, as the status header says) before the plan changed.

| # | Finding | Resolution |
|---|---|---|
| 1 (P0) | B11's `kind:"service"` in `tokens.json` breaks **Use previous core**: the released `tokens_load` refuses the whole file on an unknown kind (`socket.odin:2369, 2377`, polish and main). Agent tabs then fail the claim (`holder_adopt.odin:383`), `held_release_unclaimed` hangs them up, and `socket_tokens_enable` saves the file empty | `tokens.json` does not change. The claim reads `services.json` only and matches `{holder instance, terminal id, pid, start_time}` against `WELCOME` (§4.2, §4.4). B11 says so; a golden test keeps `tokens.json` in the released format (§6) |
| 2 (P1) | On macOS a service gets no `SIGHUP` when its holder dies, because `svc-run` leaves no slave fd open (reproduced by the reviewer) | `svc-run` keeps one slave fd at fd 100 or above (§4.4). The survival rows "Holder crash", "Logout" and "Use previous core" now say what happens (§4.5). `services-orphan.txt` runs with a plain server too (§6) |
| 3 (P1) | A dead leader with live group members can be neither stopped nor reclaimed: the holder refuses `SIGNAL` once it reaped the leader (polish `holder.odin:765`), and the `{pid, start_time}` proof fails | One stop path: the core signals the group itself after an identity check, never through the holder's `SIGNAL`. On every exit and before every start it lists the group and kills members that started at or before the observed exit (§4.3, §4.4). Invariant 1 is over the group; new scene `services-group.txt` (§6) |
| 4 (P1) | B14 missed the second Stop All site, the in-process window's quit (polish `main.odin:1066`; main `:1044`) | One function, `services_stop_all()`, called before `holder_shutdown()` at both sites, and at a quit with Keep sessions running off. `services-stopall.txt` also runs with the background core off (§4.4, §6) |
| 5 (P1) | §5's `who` values contradicted §4.6: B6's `.User` refuses Atlas; B3's `Own_Session` admits tab agents, mods, job runs and hubs; B4's `.Anyone` "approved for the local user" needed the exact `User_Here` rule; `Script` had no column; B2 had no `who` | §4.6 now names the `who` values and the explicit refusals, with a `Script` column and a phase per row. §5 has a `who` column for every command. P3 uses `.Anyone` + refusals and `.User_Here`; B3', B4' and B6's `who` are P4's to decide |
| 6 (P1) | `away` and the claim were underspecified: `holder_hung_tick` (polish `holder_client.odin:1811`) clears `held_away` after `PONG_TIMEOUT`, and §2.3 overstated today's rule; a start with no holder attached would fail and count; terminal ids repeat across holders (polish `holder_adopt.odin:349-350`) | §2.3 states today's rule in full. Services stay `away` past `PONG_TIMEOUT` until the holder is proven gone (§4.3). The new `waiting` state holds a start, uncounted, until a holder attaches. The claim checks the holder instance (§4.4) |
| 7 (P2) | Invariant 2 contradicted the replace and claim paths; invariant 3 ignored the start-timeout and kill timers; the Quint "older core" actor could not be replayed against real code; spawn-time re-hashing was unstated | Invariant 2 is "starts only from an approved hash", with replaced and deleted instances allowed in `stopping`. Invariant 3 gives each timer its state. The older-core actor is dropped from Quint and bound to two unit tests instead (`held_release_unclaimed`, released-format `tokens.json`). §4.2 states that each spawn re-hashes the bytes it parses |
| 8 (P2) | §11 against the body: §4.5, C3 and Q3 still said "only if S1 fails"; S1 ran on one version with no real login; the plist needs a stable target | C3 is pending its own approval, for P6 (§4.5, §5, Q3). P6 starts with a real login and update test. The plist names `<data>/core/current/…` and each core start rewrites it (§4.5, §11) |
| 9 (P2) | Stale text: §4.2 called the mod hash B13 (it is B18); the status header said nothing was decided, against §10 | Fixed: §4.2 says B18; the header lists what is decided |

Fable's "P3 as I'd build it" is adopted as P3's scope (§6): the registry and claim on
`services.json` only; the kept slave fd, one direct stop path and the group cleanup; services
need Keep sessions running, with no core-child backend; `service_save` is `User_Here` only, with
B5, pending specs, Inbox cards and B6 in P4 (`stopped_by_user` covers turning a service off, and
an edited spec shows "changed: review"); P3's keys are `name`, `description`, `argv`/`cmd`,
`cwd`, `pass_env`, `ports`, `open`, `health`, `restart` and `start = manual | deckhand`, with
`login` in P6 and `env` and `pin` deferred; `listener_owned_by_group` on Darwin only, beside
`page_listener_owned`; the full state machine, the depth-4 sweep and Quint without the
older-core actor; the slow-failure bell, the 512 MiB cap, the hub listing and the daemonize scene
deferred; and, for P6, a core that starts with no window, a first start that waits for the login
environment, and `deckhand` defined as core start.

One choice goes beyond Fable's list: `start_timeout_s` is deferred too, and P3 uses a fixed 60 s
start timeout.

### 12.2 The user's decision (2026-12-18): P3's API is approved

| Item | Decision | In this plan |
|---|---|---|
| A1 | The left nav gets a **Services** tab | A1 (`services`) |
| Read-only commands | `service_list`, `service_logs`. Any caller except hub (other machines) and job runs | B1, B2: `.Anyone` + refusals (§4.6); B2 narrowed below |
| Run commands | `service_start`, `service_stop`, `service_restart` `{id}`. The same callers | B3: `.Anyone` + refusals |
| Local-user commands | `service_save {id?, toml}` and `service_delete {id}`. `User_Here` only | B4, B7 |
| State and events | A `services` state section and a `service.changed` event | B8, B9 |
| Files | `<data dir>/services.json` and `<data dir>/services/<name>/` (spec, logs). **No `tokens.json` change** | B11 |
| Binary | `svc-run`, a subcommand of the core | B12 |
| Port check | `listener_owned_by_group` on macOS (Linux later), beside `page_listener_owned` | B13 |
| Stop All | Stops services first, in both stop paths | B14 |
| Keep sessions running | Services need it on | §4.1, §4.4 |
| Moved to P4 | B5 (approve or reject agent-proposed specs), B6 (enable switch), pending specs, Inbox cards, and agents starting services by name | B3', B4', B5, B6, B15 |

**2026-12-18, later (the user's decision): service logs are Mac-only in P3.** `service_logs` (B2)
is `User_Here`: the local user's window at the Mac reads raw bytes; a paired browser or phone,
a hub, Atlas, scripts, job runs, tabs and mods are refused with "Logs are available on your
Mac". The web and phone Services page shows status and controls, no log text. Line-local
redaction for non-local callers is removed (§4.7 says why).

"Any caller" is read as the command table's `.Anyone`, which already leaves out tab agents and
apps. Tab agents get services in P4, with the by-name, own-project rules. Mods are refused by
the fail-closed command map until P5. The P4, P5 and P6 items, and C3, are still pending (§5).
