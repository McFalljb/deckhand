# Deckhand mods page and services: design and plan

Status (2026-12-17): **proposal, design only, revision 2** (after review, §9). No app code has
changed and nothing here is decided until the user answers §7. Investigated at `origin/main`
10f55fc3. Every API change in §5 needs the user's approval before it is built.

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
5 API changes · 6 Phases · 7 Open questions · 8 Alternatives · 9 Review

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
- Controlling another machine's services from this one. v1 lists them and nothing more (§4.11).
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
  core (`src/holder/supervisor.odin:1-27`).
- **`GOODBYE{shutdown}`** (Stop All, `serve.odin:369`): the holder closes every master, sends
  `SIGHUP` **to each child's pid only**, waits `shutdown_wait` (1 s), and exits
  (`holder.odin:85, 982-995, 1076-1084`). A child that ignores `SIGHUP` outlives Deckhand.
- **The holder wire.** The bootstrap kinds are frozen (`src/holderwire/schema.odin:81-94`); the
  rest is grow-only. `SPAWN` and `SIGNAL{target: pid|pgroup}` exist (`schema.odin:95-115`,
  `holder.odin:766-768`). A holder change needs a `HOLDER_REV` bump (now 10, `holder.odin:39`).
- **Adoption is driven by tabs.** After a core start, terminals that no restored tab claimed are
  either hung up (when nothing can be lost) or "kept unseen" until Stop All
  (`holder_adopt.odin:418-430`, `held_release_unclaimed`, `holder_client.odin:200-207`).
- **A holder that stops answering** is not treated as gone: "It isn't started here, so it never
  runs twice" (`HELD_AWAY_TEXT`, `holder_client.odin:900`).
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
- **Owner**: *you* (`u/<name>`), *a mod* (`m/<mod_id>/<name>`) or *a project*
  (`p/<project_id>/<name>`).
- **Instance lifetime**: *persistent* (it keeps its start policy) or *session-bound* (a project
  service that an agent started: it stops when that session closes).
- **Supervisor**: the core code that applies the policy (§4.4).
- **Login agent**: the launchd (macOS) or systemd (Linux) entry that starts the core at login
  with no window. It is shared with M5.

### 4.2 Data model

A spec is a flat TOML file, parsed by the same strict line parser as `mod.toml`, so unknown keys
are refused.

| Key | Rules | Default |
|---|---|---|
| `name` | ≤ 80, one line, sanitized | required |
| `description` | ≤ 512, sanitized | "" |
| `argv` | ≤ 64 items, ≤ 16 KiB. **`argv[0]` is resolved to an absolute path when the spec is approved**, and that path is part of the hash. A missing program at start is a start error (§4.3) | `argv` or `cmd` |
| `cmd` | Run through the login shell, as `mod_exec` does (`shell_script_argv`, `src/core/commands.odin:3856`); the shell's absolute path is hashed | |
| `cwd` | Absolute, `~/…`, or relative to the owner's folder; never through a symlink out of a mod or project folder | the owner's folder, else `~` |
| `env` | `NAME=value`, ≤ 64. Values are **treated as secret** (§4.7). Not allowed in project specs | [] |
| `pass_env` | Names passed from Deckhand's login environment, as jobs' `script_env` (docs/ATLAS.md §3.7). `DECKHAND_*`/`PI_DESK_*` refused. Not allowed in project specs | [] |
| `ports` | ≤ 8, each 1024–65535. Declared and checked, not bound by Deckhand | [] |
| `open` | A loopback URL whose port is in `ports` | "" |
| `health` | `tcp:<port>`, with the port in `ports` | none: up = alive |
| `restart` | `always`, `on-failure` or `never`. Project specs: `on-failure` or `never` only | `on-failure` |
| `start` | `login`, `deckhand` or `manual`. Project specs: `manual` only | `deckhand` |
| `start_timeout_s` | 5–600: the longest `starting` may last before it counts as a failed start | 60 |
| `pin` | Files relative to `cwd` (≤ 32, ≤ 8 MiB in all) whose SHA-256 joins the spec hash | [] |

Deferred until someone needs them (§9): `nice`, `max_memory_mb`, `stop_signal`, `log_max_mb`,
HTTP health checks. Until then: stop is always `SIGTERM`, grace 10 s; logs rotate at 10 MiB × 3.

**Where specs live**

| Owner | File | Approved with |
|---|---|---|
| You | `<data dir>/services/<name>/service.toml` | itself, on save at the Mac (§4.6) |
| A mod | `<mod dir>/services/<name>.toml` | the mod: one hash, one **Approve** (§4.6) |
| A project | `<project>/.deckhand/services/<name>.toml` | itself, by hash, at the Mac. Agents may write these files, and approval is what makes them run |

**Spec hash** = SHA-256 of:
`"deckhand-service-v1\x00" || len(toml) || ":" || toml || "\x00argv0\x00" || resolved argv[0] || ("\x00pin\x00" || for each pin, sorted by path: path || "\x00" || sha256(file))`.

**Mod hash** (B13): when a mod has a `services/` folder, a new segment
`"\x00services\x00" || for each spec, sorted by name: name || "\x00" || its spec hash` is
appended. Pinned files' digests and the resolved `argv[0]` are therefore inside the mod's hash.
**Run check** (`mod_check`) re-hashes them, so an edited pinned file shows as *changed outside
Deckhand*. A mod with no `services/` folder keeps its hash.

**Registry**: `<data dir>/services.json` (0600, atomic) holds, for each id: approved hash,
pending hash, enabled, owner, `created_by`, `proposed_by` (caller and session), approved_at,
`stopped_by_user`, counters, and **the running instance**: `{pid, pgid, start_time, hash,
holder_terminal, session?}`. `start_time` is the process's start time (as `holder_pid_start`
reads it), so a pid is never mistaken for another process after reuse.

**Limits**:
- Persistent: at most 32 services per machine and 4 per mod.
- Session-bound: at most 4 running instances per session and **16 per machine**.
- Logs: 512 MiB across all services; past it, the oldest rotated files go first.

### 4.3 Lifecycle

| State | Meaning | Live process? |
|---|---|---|
| `pending` | A spec waits for approval and no approved version exists | no |
| `stopped` | Approved; not running | no |
| `starting` | Spawned; waiting for its health check (or 3 s alive without one), at most `start_timeout_s` | yes |
| `running` | Up and healthy | yes |
| `unhealthy` | Up; the last 3 health checks failed | yes |
| `stopping` | Stop signal sent, with an **intent** (below); `SIGKILL` to the group after 10 s | yes |
| `backoff` | Not running; a start is due at `next_start` | no |
| `away` | The holder is not answering. The process may still run there, so it is never started twice | unknown |
| `failed` | Held until the user acts: a crash loop or a refused start | no |

`disabled` is a flag, not a state: a disabled service is `stopped`, and no start policy applies.

**The stop intent** decides what follows `stopping`:

| Intent | After the process is gone |
|---|---|
| `stop` (the user, an allowed caller, Stop All, session end) | `stopped`; `stopped_by_user` saved when a caller asked |
| `restart` (a caller's Restart) | `starting` at once; not counted as a failure |
| `recover` (unhealthy under `on-failure`/`always`, or `start_timeout_s` passed) | `backoff`; counted as a failure |
| `replace` (a new hash was approved) | `starting` on the new spec |
| `delete`, `disable` | `stopped`, then removed or held |

**Stop wins.** A `stop` sent during any `stopping` replaces the intent, and nothing starts again
until someone sends Start. `stopped_by_user` survives core restarts.

**Rules**

- **Health while starting.** A TCP connect once a second, from the spawn until the first success
  (then `running`) or until `start_timeout_s` (then `recover`). This breaks the circle of "health
  checks start once healthy". Once `running`, checks run every 30 s with a 5 s timeout, on a
  worker thread. Three failures in a row mean `unhealthy`.
- **Restart policy on exit**:
  - `on-failure`: a non-zero exit, a signal, or `unhealthy` leads to `recover`.
  - `always`: also a zero exit.
  - `never`: `stopped`.
- **Backoff**: 1 s, 2 s, 4 s … up to 5 min. It resets after 10 min in `running`.
- **Crash loop**: 5 failed starts within 10 min means `failed` ("keeps exiting: code 1").
- **Slow failures**: the bell also rings after 5 failures in a row with no 10 min run between
  them, even when they are spread out. The service stays in `backoff` and keeps trying. A crash
  loop rings the bell too. Both carry **Restart** and **Logs**.
- **Start errors are transient.** A missing `cwd` (a volume not mounted yet), a missing program,
  or no login environment yet are start errors. Each one goes to `backoff` and counts as a
  failure, so 5 in a row still means `failed`. At login, the first start waits for the login
  environment probe, as jobs do (`jobs.odin`, `env_until`).
- **A port in use** by another program means `backoff` with "Port 8787 is in use by <name>, pid
  N". Five in a row means `failed`. Deckhand never signals a process it did not start (§4.4).
  Two specs that declare the same port are refused when proposed or approved.
- **Holder not answering**: every service it held goes to `away`, and none is started elsewhere.
  Only when the holder is **proven gone** do they go to `backoff`: either the reconnect finds no
  holder, or each recorded `{pid, start_time}` is dead. This follows the rule at
  `holder_client.odin:900`.
- **A program that daemonizes itself.** If the main process exits 0 within 3 s while its
  declared port is still held by a process of its group, the service is `failed` with "It
  started a background copy of itself and exited. Run it in the foreground." Deckhand then stops
  the group (§4.4).
- **An approved version keeps running.** A new hash waits as `pending_hash`. On approval, a
  `replace` stop follows.

### 4.4 Where the supervisor runs (recommendation: core policy, holder as process keeper)

| Option | Survives core crash and update | Holder change | Cost and risk |
|---|---|---|---|
| **A. A holder terminal per service as its process handle; output to a log file; policy in the core** (recommended) | yes | **none** | The PTY is unused for I/O; the core must claim service terminals explicitly (below) |
| B. New helper `deckhand-svcd` | yes | none | A new wire, new trust checks and a new upgrade path (plans/background-core.md §5, §7.3) |
| C. Policy in the holder | yes | **large**, a `HOLDER_REV` bump per tweak | Breaks "no policy"; a bug there ends every session |
| D. A LaunchAgent per service (`KeepAlive`) | yes | none | One Background Items notice per service, orphans after uninstall, secrets in plists, no health or port check, a different design on Linux |
| E. Core children adopted with kqueue after a restart | yes | none | Rebuilds the holder's adoption; non-children cannot be `waitpid`ed |

**How A works**

- **Spawn.** `holder_spawn(argv, cwd, env, 80, 24, 0, 0)` (`holder_client.odin:902`), with argv
  `[<serve bin>, "svc-run", "--log", <log path>, "--", <resolved argv>…]`. `svc-run` is a small
  subcommand of `deckhand-core-serve`. It:
  1. opens `<data dir>/services/<id>/logs/current.log` with `O_WRONLY|O_APPEND|O_CREAT` and
     mode 0600;
  2. `dup2`s it onto stdout and stderr;
  3. opens `/dev/null` as stdin;
  4. raises `RLIMIT_NOFILE`;
  5. writes a start line ("— started pid N, spec 3f2a…");
  6. `execv`s the program.

  The program has no terminal on its stdio, so it behaves as it would under systemd or launchd:
  no TTY colours, no interactive prompts. The PTY is only the holder's **handle**: the child is a
  session leader (`pgid == pid`), and the holder reaps it, reports `EXITED`, and signals its
  group.
- **Logs survive the core being away.** The program writes to the file directly, so a core
  crash, update or long absence loses nothing. The core rotates by copy-truncate (copy
  `current.log` to `.1`, truncate). `O_APPEND` writers continue at the new end. Rotation is
  checked each minute and at core start. While no core runs, a log can grow past its cap; the
  next core start rotates it. The core writes an exit line ("— exited 1 after 2 m").
- **Claiming after a core start** comes before the tab rules. `holder_adopt` first matches
  `WELCOME`'s terminals against `services.json`'s recorded `holder_terminal` and `pid` (backed by
  `tokens.json`'s `kind:"service"` entry, which is MAC'd with the holder's key). Only then does it
  apply `held_release_unclaimed` to what is left. A matched terminal is `running` (health is
  re-checked). If it runs a hash that is no longer approved, a `replace` stop follows. A service
  terminal with no registry entry (deleted while the core was away) is stopped with the stop
  sequence.
- **The stop sequence is the core's, not the holder's.** For each service:
  1. `SIGNAL{TERM, pgroup}`;
  2. wait up to 10 s for `EXITED`;
  3. `SIGNAL{KILL, pgroup}`;
  4. if the holder is gone, `kill(-pgid)` directly, after checking `{pid, start_time}`.

  **Stop All** (`serve_stop`, `serve.odin:369`) runs this for every service, in parallel and
  bounded to 12 s in all, **before** `holder_shutdown()` sends `GOODBYE{shutdown}`. So the
  holder's pid-only `SIGHUP` and 1 s wait (`holder.odin:982-995`) never decide a service's fate.
- **Orphans.** A service process that outlived its holder (it ignored `SIGHUP` when the holder
  crashed or shut down) still holds its port. At the next core start, a recorded instance whose
  `{pid, start_time}` is still alive and whose terminal no holder lists is **ours**. The core
  stops its group with the stop sequence, then starts the service again by policy. "Never signal
  what Deckhand did not start" holds because ownership is proven by pid and start time, not by
  port.
- **Port and owner check** (replacing `page_listener_owned` for both uses):
  `listener_owned_by_group(pgid, port)` asks whether any process in the group listens on `port`,
  on `127.0.0.1`, `::1`, `0.0.0.0` or `::`.
  - Darwin: `proc_listpgrppids` for the group's pids, then `PROC_PIDLISTFDS` sized by a first
    call (no 1024 cap), `PROC_PIDFDSOCKETINFO` for IPv4 and IPv6.
  - Linux: `/proc/<pid>/stat` for the group, the socket inodes of `/proc/<pid>/fd`, matched with
    `/proc/net/tcp` and `/proc/net/tcp6`.

  The same scan tells "in use by another program" (with its name and pid) from "ours". It also
  finds a **wildcard bind**: the card then says, in amber, "Reachable from your network (listens
  on all addresses)". That is in P3, not later.
- **Idle**: a new `Idle_Facts.service` (an enabled service running, due, or `away`) keeps the core
  up.
- **Keep sessions running off.** With no holder, `svc-run` runs as a core child under the same
  rules, and services stop with the core. The Services page says so.

### 4.5 Reboot, quit and what survives what

**The login agent (shared with M5).** A launchd agent with `RunAtLoad`, no `KeepAlive`, and
`LimitLoadToSessionType=Aqua`. It runs `deckhand-core-serve launch --login`, which runs today's
launcher (unique label, ready check) and exits. The core starts with no window, and exits again
if no enabled service has `start=login` and no job has a schedule.

- **Installed with `SMAppService.agent`**, from a plist inside the bundle. It shows in System
  Settings › General › Login Items and goes away with the app. **Spike S1 runs before P3** (§6)
  to learn whether this works for "Deckhand Self-Signed" builds on macOS 14, 15 and 26.
  **Result (§11):** it registers and runs, but every update breaks it (the launch constraint pins
  the agent's cdhash), so S1 recommends C3 for self-signed builds.
- **The fallback**, a plist written to `~/Library/LaunchAgents`, reverses a rule the code states
  today (`launchd_test.odin:6`: that folder is never written). It is therefore **its own approval
  item** (C3), decided only if S1 fails.
- **Off by default.** The first approval of a `start=login` service (or, under M5, a job
  schedule) asks: "Start Deckhand's background core when you log in? It runs N services and your
  scheduled jobs." The answers are **Turn On** and **Not Now**. With Not Now, those services
  start when Deckhand next opens.
- **Settings › Sessions & files › Start at login** (`set_login_agent`, `User_Here`) shows On, Off,
  Needs approval in System Settings, or Not available in this build.
- **Linux:** `systemctl --user enable deckhand-core`. Starting at boot without a login needs
  linger, which stays the user's choice.

**What survives what**

| Event | Services |
|---|---|
| ⌘Q or closing the window | Keep running, supervised |
| Update (core handover, holder re-exec) | Keep running: same pid, no restart, no log gap |
| Core crash | Keep running in the holder; the relaunched core claims them |
| Core crash-looping (the holder's supervisor gave up) | Keep running, **unsupervised** (no restarts, no rotation) until a core is back. The page says so when it reconnects |
| **Use previous core** (a core from before services existed) | Keep running, **unsupervised**. That core does not know them: it reports them as "kept sessions [that] weren't restored" (`holder_kept_text`), and its Stop All ends them only by the holder's pid `SIGHUP`. A server that ignores `SIGHUP` becomes an orphan, which the next services-aware core reclaims (§4.4) |
| **Run sessions in a background core** off | The only supervisor is the window's process. ⌘Q (which then asks while sessions or services run) ends supervision. Services keep running in the holder, unsupervised, until Deckhand opens again |
| Holder crash or replacement | The processes usually end with their PTY; any that ignored `SIGHUP` are orphans. Either way the core restarts each service once the holder is proven gone, after stopping any orphan |
| Holder not answering | `away`: nothing is started twice (§4.3) |
| **Quit Deckhand and Stop All Sessions…** | **Stop**, with the stop sequence (Q1). The dialog says "Stops 4 sessions and 2 services". They start again at the next core start per their start policy |
| Logout, restart of the Mac | Stop. At login: `start=login` services start through the login agent if it is on, else when Deckhand opens |
| The core idles out | It cannot while an enabled service runs, is due, or is `away` |
| A mod is disabled, quarantined, reverted or deleted | Its services stop and do not start again until it runs |
| The session that started a session-bound instance closes | That instance stops |
| A project is removed | Its services stop; their approvals are kept, disabled |
| Restart without mods | Mod services stop; others keep running |

### 4.6 Ownership and authority

Callers follow `Caller_Kind` (`src/core/commands.odin:1063`). Following AGENTS.md, the caller
decides authority: **one command, `service_save`, gives an approved spec when the local user saves
it and a pending one for every other caller.**

| Action | Local user (`ui`) | Paired browser | Hub | Atlas (`control`) | A tab's agent (`panel`) | Job run | Mod (`service` cap) |
|---|---|---|---|---|---|---|---|
| List, status | all | all | all | all | its project's, plus others' status without spec | list | its own |
| Logs | all | all | — | all | its project's | no | its own |
| `service_save` (create or edit a user spec) | approved at once | pending | refused | pending | refused (writes a project spec file instead) | refused | no (declared in its files) |
| Approve, reject | yes (`User_Here`) | no ("At your Mac") | no | no | no | no | no |
| Start, stop, restart | all | all | refused (v1) | all | **its project's approved services, by name**, in its own session (`Own_Session`) | no | its own |
| Enable, disable | yes | disable only | no | disable only | no | no | no |
| Delete | yes, asks first (`Delete` class) | no | no | pending ones it made | no | no | no |

**Agents start services by name, never by command line.** This is how app tabs already work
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

**Mods.** A new capability, `service`, lets a mod declare services in `services/*.toml` and
start, stop, restart and read the logs of its own services. It does not grant `mod_exec`.
Because it runs programs, it is **gated exactly like `exec`**:
- it joins the every-dial check in `mod_host.odin:2093-2101`, so every new version waits for
  approval of the exact bytes on every Safety Dial setting, Free included;
- it joins `MOD_CAPS_RUN_CODE` (`mod_host.odin:2887`), so a granted agent edit of a user's
  service mod also waits;
- `mod_cap_warning` gives it an exec-strength warning in amber on the card, in the Inbox and in
  Settings: "Runs a program on this Mac in the background, also at login".

**Approvals.** A pending spec appears in the Atlas Inbox and rings the bell. Its card shows:
- the resolved program path and arguments (or `cmd`), and the folder;
- the `env` names (values on **Show**) and the `pass_env` names;
- ports, policies, owner and who proposed it;
- "Starts at login" when it does;
- "Program files are not pinned" when `argv` points into a folder that agents can write (a
  project or mod folder) and no `pin` covers it.

Every new version waits for approval on every dial. The ledger records each approval.

### 4.7 Secrets, logs and privacy

- Deckhand stores **no secret values**. Literal `env` values sit in `service.toml` (0600). They
  are never logged, never put in events or `get_state`, and shown to the local UI only on
  **Show**. Credentials should come from `pass_env` (user and mod specs only) or from the
  program's own store (for example `gh auth`'s Keychain entry).
- Logs: 0600 files, 10 MiB × 3 per service, 512 MiB in all. They never leave the Mac, except to
  the user's paired browser, which already sees terminal output.
- When agents and mods read logs (`service_logs`), Deckhand applies `redact_secrets`, cuts out
  `env` and `pass_env` values (as `script_env` does, docs/ATLAS.md), and caps the reply at
  256 KiB.
- The command log has one line per start and exit, with the command redacted
  (`mod_exec_one_line`), and never the output.

### 4.8 How agents find and use services

- `service_list` and `service.changed` events (§4.9). An agent that started a dev server waits
  for `running` instead of sleeping.
- Tools in each agent's command mirror (`integrations/pi/lib/commands.ts`, the Claude plugin's
  `deckhand service …`, Codex's MCP tools): `service_list`, `service_logs`, `service_start`,
  `service_stop`, `service_restart`.
- Their description: "To run a server beyond your turn, declare it in
  `.deckhand/services/<name>.toml` and call `service_start` with its name. The user approves it
  the first time and after each change. It stops when this session closes."
- `browser_open` on a service's `open` URL works as today, because the URL is loopback.

### 4.9 State, events and UI

**State.** The new section `services` reaches clients at two levels of detail:

- **UI clients** (the window replica and paired browsers) get every field: id, name, description,
  owner, machine, status, health, ports, open, pid, started_at, restarts, last exit, hash,
  pending_hash, enabled, start, restart, session, wildcard, and `away`.
- **`get_state`** (agents, Atlas, mods with `read_state`) gets only id, owner, status, health,
  ports, open, restarts, last exit and session. `name` is included, one line and marked as data.
  The description and the spec are left out, as mod panels are kept out (prompt-injection
  isolation).

`service_list{id}` gives an allowed caller the spec, with `env` values hidden.

**Events.** `service.changed{id, status, health, restarts, last_exit}` (with `read_state`).

**UI**

- **Services** in the Bridge navigation, under **Mods**. Its badge shows the number running, and
  a red dot when one has failed.
- **The Services page** (left tab `services`): the same centred grid, grouped by machine, ordered
  failed, `away`, unhealthy, running, stopped, pending.

```
┌──────────────────────────────────────────────┐
│ ● Running   PR dashboard              :8787  │
│ m/pr-dash/server · mod PR Dashboard          │
│ up 3 d · 2 restarts · last exit 1 (Dec 14)   │
│ [Open ↗] [Logs] [Restart] [Stop]          ⋯  │
└──────────────────────────────────────────────┘
```

- **Logs** open a drawer that follows the file while it is open (`service_logs{since}` once a
  second). It offers **Pause**, **Copy**, **Reveal log file** and search. Which service's drawer
  is open is `view.page_detail{page:"services", id}`.
- **Pending** cards show the approval card with **Approve** and **Reject…**; on the web they show
  "At your Mac".
- **Session-bound** cards say "Started by pi in <session> · stops when it closes" and offer
  **Keep running…**.
- **Empty page**: "No services. A service keeps a program like a local web server running, even
  after a restart of your Mac." **New service…** opens a form that fills a `service.toml` through
  `service_save`.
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

Each core supervises its own services. In v1 the hub **lists** another machine's services on the
Services page under its name, through the machine mirror (as `machine_jobs` does), with status
only: no start, stop, logs or open. Control and **Open ↗** through **Open web page…**
(`machine_page.odin`) come later.

### 4.12 Worked example: the user's PR dashboard mod

Today (we assume `deck.exec` from `init.lua`): the server dies after at most 24 h, on every
update, on Stop All, at reboot and when the mod reloads. After a crash it is reaped and the mod
starts paused. Its output arrives only when it ends.

After (P5):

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

## 5. API changes (each needs the user's approval)

| # | Change | Kind | Phase |
|---|---|---|---|
| A1 | `Left_Tab` gains `mods` and `services` | state and command enum, grow-only (`released-v1.json`) | P1, P3 |
| A2 | `set_page_detail{page, id}`; state `view.page_detail` | command and view state | P1 |
| A3 | `mod.toml` keys `icon` and `open` (`details`, `action:`, `service:`, `url:`) | mod manifest | P2 |
| A4 | `mod_open{mod_id}`, `who = .User`; added to `MOD_DENIED_COMMANDS` | command | P2 |
| A5 | `Atlas_Wire_Mod` gains `icon`, `open`, `services` | window wire | P2, P5 |
| A6 | A native origin label "Opened by mod <name>" on browser tabs a card opened | tab record, UI | P2 |
| B1 | `service_list{id?}` (Query; scoped per §4.6) | command | P3 |
| B2 | `service_logs{id, since?, max_bytes?}` | command | P3 |
| B3 | `service_start`, `service_stop`, `service_restart` `{id}` or `{project_id, name}` (`Own_Session`: tab agents by name, their project only) | commands | P3, P4 |
| B4 | `service_save{id?, toml}` (Anyone: approved for the local user, pending for every other caller) | command | P3 |
| B5 | `service_approve{id, hash, keep?}`, `service_reject{id}` (`User_Here`) | commands | P3, P4 |
| B6 | `service_enable{id, enabled}` (User; `enabled:true` is `User_Here`) | command | P3 |
| B7 | `service_delete{id, confirm?}` (`Delete` class) | command | P3 |
| B8 | State section `services`, at two levels of detail (§4.9) | state | P3 |
| B9 | Event `service.changed` | event | P3 |
| B10 | `Idle_Facts.service` | internal | P3 |
| B11 | `tokens.json` terminal `kind:"service"`; `services.json` with `{pid, pgid, start_time, hash, holder_terminal}` per instance; `<data dir>/services/<name>/` | persisted files, grow-only | P3 |
| B12 | `deckhand-core-serve svc-run` | binary | P3 |
| B13 | `listener_owned_by_group(pgid, port)` (Darwin and Linux, IPv4 and IPv6, wildcard) replacing `page_listener_owned` | internal; changes Open web page's check too | P3 |
| B14 | Stop All runs the services' stop sequence before `GOODBYE{shutdown}` | quit behaviour | P3 |
| B15 | Project spec files `<project>/.deckhand/services/<name>.toml` (approved by hash; `env`/`pass_env` refused; `start=manual`; `restart` never or on-failure) | project file | P4 |
| B16 | Integration tools: `service_list`, `service_logs`, `service_start`, `service_stop`, `service_restart` | integrations | P4 |
| B17 | `Mod_Cap.Service` (`service`), gated like `exec` (every dial, `MOD_CAPS_RUN_CODE`, card warning) | capability | P5 |
| B18 | Mod hash gains the optional `services` segment (spec hashes, so pinned-file digests and resolved `argv[0]`) | mod approval | P5 |
| C1 | `set_login_agent{on}` (`User_Here`); state `settings.login_agent {on, status}` | command and state | P6 |
| C2 | `deckhand-core-serve launch --login`; an `SMAppService` agent plist in the bundle | install | P6 |
| C3 | **Only if S1 fails:** write and remove a plist in `~/Library/LaunchAgents` (reverses `launchd_test.odin:6`) | install policy | P6 |
| — | **Holder wire, `src/holder`, `src/trust`: no change. No `HOLDER_REV` bump.** | — | — |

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
recommendation in §11.

**P3. Services core, user services (M–L).** `services.odin` (parser, hash, state machine,
`services_check()`), `services_run.odin` (spawn through `svc-run`, logs and rotation, the claim
before the tab rules, the stop sequence, orphan reclaim, the TCP health worker),
`listener_owned_by_group`, the wildcard warning, B1–B14, Services page, logs drawer, Stop All
dialog.
- `services_check()` runs after every command in tests and scenes. Invariants:
  1. At most one live process per id.
  2. A live process runs an approved hash.
  3. A timer exists only in `backoff`.
  4. `stopped_by_user` means no timer.
  5. No start while `away`.
  6. Declared ports are unique among enabled specs.
  7. The limits in §4.2 hold.
  8. Each recorded instance is listed by the holder or proven dead.
- Exhaustive: 2 services sharing a port, every sequence to depth 4 over {start, stop, **stop
  during stopping**, restart, exit 0, exit 1, health fail, start timeout, timer, core restart,
  **holder not answering**, holder gone, approve new hash, disable}. After each step:
  `services_check()` and a reference twin. Count the "sometimes" branches (backoff, crash loop,
  slow-failure bell, port refusal, claim, orphan reclaim, stop beating restart, `away` held) and
  require each above zero.
- **Formal (AGENTS.md rule 7):** `tests/formal/quint/service_supervisor.qnt` (~200 lines). It
  models core crash and handover, the claim, stop-intent races, approval while the core is away,
  holder away versus gone, and **a service terminal seen by a core that does not know services**
  (Use previous core). Invariants: no double start; stop wins; an unapproved hash never starts;
  an older core never restarts a service, and a newer one reclaims it. ITF traces are replayed
  against the real transition function in `src/core/formal_itf_replay_test.odin`, with
  negative-control mutants.
- Scenes:
  - `services-basic.txt`: start, health, crash loop, port in use, logs, rotation.
  - `services-handover.txt`: `kill -9` the core, then an update. Same pid, no second start, no
    log gap.
  - `services-stopall.txt`: a stand-in server that **ignores `SIGHUP` and `SIGTERM`** is killed
    by the group `SIGKILL` within the bound.
  - `services-orphan.txt`: kill the holder while a `SIGHUP`-ignoring server runs. The next core
    stops the orphan, frees the port and starts the service again.
  - `services-holder-away.txt`: a stalled holder gives `away` and no second instance.
  - `services-daemonize.txt`.
- Docs: GUIDE "Services" and the survival table in "How Deckhand runs"; PERSISTENCE.md;
  PROTOCOL.md; DEVELOPING source map.
- Risk: logs grow past their cap while no core runs (stated in GUIDE).

**P4. Project services and agents (M).** B3 by name, B15, the Allow bar, session-bound instances,
**Keep running**, Inbox cards, B16, tool descriptions.
- Tests:
  - The authority matrix over every caller for every `service_*` command (§4.6 as a table).
  - A tab agent's start of an unapproved or edited spec runs nothing and leaves state unchanged
    except the pending card.
  - Project specs with `env`, `pass_env`, `start≠manual` or `restart=always` are refused.
  - Session-bound instances stop with their session (a third object in the exhaustive test).
  - The 16-instance machine limit.
  - A scene with a control caller standing in for an agent.
- Docs: GUIDE, ATLAS.md (Inbox), HARNESSES.md (tools).

**P5. Mod services and the example (M).** B17, B18, `open = "service:…"`,
`examples/mods/pr-dashboard/`.
- Tests:
  - Hash golden for mods without `services/`.
  - An edit to a spec or a pinned file is `Out_Of_Band`; the approved version keeps running.
  - `service` waits for approval on Free (fails if the gate is left at `.Exec` only).
  - A granted edit of a service mod waits (`MOD_CAPS_RUN_CODE`).
  - Mod lifecycle × service state, exhaustively.
  - The group owner check for `service:` opens.
- Docs: GUIDE "Mods and capabilities", the example's README.

**P6. Start at login (M; also M5's login agent).** C1, C2 (or C3), the first-time prompt, Linux
`enable`.
- Tests:
  - A plist content unit test.
  - `launch --login` in test mode exits with only manual services and starts `start=login` ones.
  - The first start waits for the login environment.
  - A **manual release checklist**: a real logout and login, and a real reboot, on macOS 14, 15
    and 26. Check the services back, the Login Items entry, and that turning it off in System
    Settings is reflected (stops the agent, shows in `settings.login_agent`, and is not undone by
    the next update). S1 could not verify the switch-off (§11). The login-time check also covers
    whether an update leaves the plist agent startable (§11).
- Docs: GUIDE, ROADMAP (M5 row), PERSISTENCE.

**P7. Later, each on its own.** Deferred spec keys (`nice`, `max_memory_mb`, `stop_signal`,
`log_max_mb`, HTTP health), `accent`, other machines' services beyond the list, Inspector rows,
**Run as service…** from a shell tab, **Attach in a tab**.

---

## 7. Open questions for the user

Settled in review and reflected above (§9), unless the user says otherwise: agents start
services by name from approved project declarations, with no `pass_env` (was Q4 and Q12); other
machines' services are list-only in v1 (was Q10); external URLs on cards are out of scope (was
Q6).

| # | Question | Recommendation |
|---|---|---|
| Q1 | Should **Quit Deckhand and Stop All Sessions…** also stop services? | **Yes**, with the stop sequence, and the dialog lists them. They come back at the next core start per their start policy |
| Q2 | Should services run as holder-kept processes with policy in the core (A), or under a new helper process (B)? | **A**: no holder change, and it reuses the tested crash and update paths |
| Q3 | Which login-agent mechanism? | **SMAppService** if S1 works on self-signed builds. Otherwise decide C3 (a `~/Library/LaunchAgents` plist) on its own. Either way off by default and shared with M5 |
| Q5 | Should mod services need a new `service` capability, or reuse `exec`? | **A new `service` capability**, gated exactly like `exec`. A fixed, approved command is narrower than "run any command" |
| Q7 | Where does **Open ↗** put the browser tab? | The session on screen, else the last of this Mac's you looked at, else a new chat (the **Open web page…** rule) |
| Q8 | Keep the mods list in Settings too? | **No**: Settings keeps the switches and links to the Mods page |
| Q9 | Should `pin` be required when a program lives in an agent-writable folder? | **Optional, with a warning** on the approval card; revisit after P5 |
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
- **Longer `mod_exec` timeouts.** No restart policy or live logs, and it hands `exec` to a mod
  that needs one fixed command.
- **Docker or Compose.** A heavy dependency; users may make Docker a service's command.
- **A mod's own page inside the Mods page, and `panel:` targets.** Cut in review (§9) to keep v1
  small; a mod already has panels, actions and its service's page.
- **Leaving mods in Settings.** The user looked and did not find them.

---

## 9. Review

Revision 2 follows a review of revision 1 (`5207ff9e`). The verdict was approve-with-changes.
Each finding was checked against the cited code before it was changed.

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
