# Deckhand mods page and services: design and plan

Status (2026-12-17): **proposal, design only.** No app code has changed and nothing here is
decided until the user answers §7. Investigated at `origin/main` 10f55fc3. Every API change in
§5 needs the user's approval before it is built.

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
alive. Each service runs as a session-holder terminal with no tab. The core applies its restart
policy, and a login agent starts it again after a reboot. The holder's code and wire do not
change.

Contents: 1 Problem and goals · 2 Current state · 3 Part A: the Mods page · 4 Part B: services ·
5 API changes · 6 Phases · 7 Open questions · 8 Alternatives

---

## 1. Problem and goals

**Goals**

- G1. Mods are easy to find. A **Mods** entry in the Bridge's navigation (beside **All jobs** and
  **Usage**) opens a page of cards. Each card shows the mod's name, status, description, version,
  last use and what it may do.
- G2. A mod can choose what its card opens: a local web page (its own server), its own page, one
  of its actions, or its details. A card can never pose as Deckhand, another mod or an outside
  website.
- G3. Deckhand keeps long-running programs alive like a small systemd. These are **services**:
  web servers that agents, mods or the user start. Each has a restart policy, a start policy
  (at login, with Deckhand, or by hand), logs and a status.
- G4. Services survive what sessions survive (window close, core crash, update), and also a
  reboot: a login agent starts them again.
- G5. The authority stays explicit. Running a program for good, or at login, needs the local
  user's approval of its exact spec. Approval is by hash, as for exec mods.
- G6. Parity: every button is a command, so agents, Atlas and scripts can do what the UI does
  (ROADMAP principle 1).

**Non-goals (v1)**

- Processes that literally survive a reboot. Nothing can. "Survive reboots" means *start again at
  login*.
- Starting services before login (a LaunchDaemon, root). Services run as the user, in the user's
  login session.
- Containers, cgroups, sandboxing or network isolation of services. A service is trusted once
  approved, as an exec mod is.
- Serving a service through web access, or to a phone. Its page opens in a browser tab on the Mac
  only.
- Creating or approving services on another machine. In v1 another machine's services are listed
  and controlled, not created (Q10).
- A mod drawing its whole card. The card is Deckhand's; a mod supplies only validated fields.

---

## 2. Current state

### 2.1 Mods

| What | Where | Note |
|---|---|---|
| Manifest | `mod.toml`: `id`, `version`, `api`, `name` (≤128), `description` (≤512), `created_by`, `claim`, `metric`, `baseline_metric`, `enabled`, `capabilities` (`Mod_Manifest`, `src/core/mod_host.odin:91`) | A strict line parser: **unknown keys and any section but `[mod]` are refused** (`mod_host.odin:864-980`) |
| Status | `Loaded`, `Disabled`, `Pending_Approval`, `Disabled_Blame`, `Out_Of_Band`, `Error`; derived in one place (`mod_status`, `mod_host.odin:310`) | One source of truth |
| Approval | SHA-256 over `mod.toml`, `init.lua` and `ui/` (`mod_host.odin:193`); `mod_approve` is `User_Here` (`command_table.odin:435`) | An exec mod's every new version waits for approval on every Safety Dial setting |
| Capabilities | `display`, `read_state`, `focus`, `send_text`, `run_process`, `file_write`, `network`, `harness_overlay`, `exec` (`src/core/mod_caller.odin:25-37`); fail-closed command map (`mod_caller.odin:169`) | `exec` card warning: "Can run any command on this Mac" (`mod_caller.odin:263`) |
| Mod UI | panels, bars, styles (`src/core/mod_surfaces.odin`), palette actions (`mod_register_action`), `ui/**.lua` components (docs/UI-API.md "Where components live") | A click sends `mod.action`: the mod acts as itself, never as the user (`mod_caller.odin:297`) |
| Listing | `mod_list` (Query); the window reads `atlas.mods` (`Atlas_Wire_Mod`, `src/core/atlas_wire.odin:371`): name, version, description, status, hold, hash, caps, pending caps, errors, uses, last used, last error, host mode, actions | The data a card needs exists already |
| The only UI | Settings › Safety › Mods: a list of cards (`ui/deckhand/components/settings.lua:282-320`, section id `mods` at `:34`); Atlas's Inbox for pending ones | Settings is not where users look for "what's running" |
| Navigation | `deckhand.navigation` (`ui/deckhand/components/navigation.lua:13-18`): Dry Docks, the library links (Projects, Chats, Open in IDE: `projects.lua:145-151`), All jobs, Usage, Settings | Global pages are left tabs: `docks`, `inventory`, `all_jobs` (`ui/deckhand/root.lua:88-91, 227`; `Left_Tab`, `src/core/state.odin:283`) |

### 2.2 How a long-running program can run today

Take the user's PR web server mod. It could use any of these, and each one falls short:

| Way | What happens to the server | Source |
|---|---|---|
| `deck.exec` from the mod (`mod_exec`) | **Killed** after at most 24 h (`timeout_s`), and also on every update or core handover, because `serve_stop` calls `mod_exec_shutdown` (`src/coremain/serve.odin:376`). Also killed on Stop All, on any mod-host restart, reload or disable, and when its token is revoked. After a core crash the next start reaps it (`mod_exec_reap_orphans`, `mod_exec.odin:268`), and the mods start **paused** (`mod_host.odin` header). Its output arrives only when it ends, capped at 1 MiB, with no restart and no live logs. While it runs it keeps the core from idling out (`core_idle_facts`, `src/core/core_loop.odin:222`). | `src/core/mod_exec.odin:1-25` |
| A shell tab | Survives window close, core crash and updates (the holder). Ends at Stop All, logout and reboot. A restored shell **starts fresh**: the server is not run again. It also takes up a tab. | GUIDE.md "How Deckhand runs" |
| An app tab (`.deckhand/apps.json`) | Ends when the window closes or updates | docs/ENGINE-BRIDGE.md "Starting one" |
| pi background shells | End with the agent's turn or process | GUIDE.md "Background shells" |
| A job | Bounded runs with timeouts. A job is not a daemon. | docs/ATLAS.md §4–5 |
| A hand-written launchd plist | Works, but outside Deckhand: no status, logs, approval or card | — |

### 2.3 Process lifetime today

- **The holder** (`src/holder`) keeps PTY children across core crashes, updates and its own
  re-exec. It is a launchd job per login, so it stops at logout. It exits after 10 s with no core
  and no running terminal (`IDLE_EXIT`, `src/holder/holder.odin:44`). It has no policy: "PTYs,
  children, reaping, offsets, tails … No parsing or policy" (plans/background-core.md §3). It also
  relaunches a crashed core (`src/holder/supervisor.odin:1-27`).
- **The holder wire.** The bootstrap kinds (`HELLO`, `WELCOME`, `REFUSED`, `UPGRADE`,
  `UPGRADE_FAILED`) are frozen (`src/holderwire/schema.odin:81-94`); the rest is grow-only.
  `SPAWN{argv, env, cwd, cols, rows, …}` and `SIGNAL{signal, target: pid|pgroup}` are what a
  service needs (`schema.odin:95-115`, `holder.odin:766-768`). Changing `src/holder`,
  `src/holderwire` or `src/trust` needs a `HOLDER_REV` bump (now 10, `holder.odin:39`), and
  `schema/released-holder.json` is never re-cut.
- **Kept terminals** are claimed by the next core through `tokens.json`, keyed by holder terminal,
  with a `kind` per terminal and an HMAC from the holder's key (docs/PERSISTENCE.md "Kept
  sessions"). Terminals that no tab claims keep running unseen until Stop All (GUIDE.md "Sessions
  with no tab").
- **The core** exits after 10 idle minutes (`CORE_IDLE_EXIT`, `core_loop.odin:207`). It stays up
  while one of these holds: a window, a tab process, a job run, a job schedule, a busy machine
  link, web access, or a mod exec (`Idle_Facts`, `core_loop.odin:209`).
- **No login agent exists.** The launchd jobs use unique labels and their plists are removed
  (`src/core/launchd_darwin.odin:9`). `~/Library/LaunchAgents` is never written
  (`src/core/launchd_test.odin:6`). An SMAppService login agent was deferred to **M5, "jobs while
  closed"**, which is not started (ROADMAP Phase 6; plans/background-core.md §6). On Linux the
  core is a systemd user unit that is never enabled; linger is the user's choice
  (`src/core/launch_linux.odin:1-25`).
- **Stop All** (`holder_shutdown`, `src/core/holder_client.odin:1179`) ends every holder
  terminal. Logout and reboot end everything.

### 2.4 Gaps

1. Nothing in the main UI lists mods; Settings › Safety is a place for safety switches, not a
   place to look for what runs.
2. A mod cannot say what clicking it does.
3. No program can run "for good": each way in §2.2 ends on an update, Stop All, a reboot, or
   sooner.
4. Deckhand has no restart policy, health check, port check or log rotation for a program it did
   not start as a tab.
5. Nothing runs at login. M5 would add that for jobs, and services need the same.

---

## 3. Part A: the Mods page

### 3.1 Where it is

- A **Mods** button in `deckhand.navigation`, between **All jobs** and **Usage**. Its icon is
  `puzzle` (new) or `deck`. Its badge counts the mods that need you: pending approval, changed
  outside Deckhand, quarantined or in error (`mod_pending_count_fast`, `mod_host.odin:372`). In a
  short window it shows only the icon, as the others do.
- It opens a global page, like All jobs: the new left tab `mods`
  (`set_left_tab{tab:"mods"}`), drawn by `canvas()` in `root.lua` from a new component
  `deckhand.mods`.
- The palette has **Show mods**.
- **Settings › Safety › Mods** keeps its global switches (Lua mods enabled, Mods may hide rows,
  the Safety Dial, Pause, Run check, Reload all, Restart without mods). Its list is replaced by
  **Open Mods page →**. There is then one list of mods (Q8). The `settings_mods` focus target
  opens the Mods page.

### 3.2 The page

A contained, centred column (max width ~1100 px), as Dry Docks and Usage use. From top to bottom:

1. **Header.** "Mods" · *N installed · M on* · buttons **Check mods**, **Reload all** and
   **Settings…** (to Settings › Safety › Mods). When mods are paused, a bar says "Mods are
   paused" with **Resume**. When Lua mods are off: "Lua mods are off" with **Turn on…**, which
   opens Settings because that switch is `User_Here`.
2. **Filter.** Shown from 9 mods on: a search field (name, id, description) and chips: **All**,
   **Needs you**, **On**, **Off**.
3. **Grid.** Cards, 1–3 columns by width. The order is: those that need you first (pending,
   changed outside Deckhand, quarantined, error), then the ones that are on, then the ones that
   are off. Within each group the order is by name. The order is stable, so a card does not move
   under the pointer.

**A card**, drawn by bundled code only:

```
┌──────────────────────────────────────────────┐
│ [icon] PR Dashboard            v1.4 · ● On   │
│ Serves a GitHub PR dashboard on localhost.   │  ← description, 3 lines, then "…"
│ [exec] [service] [network]   Used 2 h ago    │  ← capabilities: exec and service in amber
│ ● Service running · :8787 · up 3 d           │  ← only with services (Part B)
│ Opens 127.0.0.1:8787 in a browser tab   [⏻] ⋯│  ← open label (bundled text); toggle; menu
└──────────────────────────────────────────────┘
```

- **Status pill** (from `mod_status`; the words already used in Settings):

  | `mod_status` | Pill | Tone |
  |---|---|---|
  | `Loaded` | On | done |
  | `Disabled` (by the user or the master switch) | Off | muted |
  | `Pending_Approval` | Needs approval | waiting |
  | `Disabled_Blame` | Quarantined | error |
  | `Out_Of_Band` | Changed outside Deckhand | error |
  | `Error` | Error | error |
  | (any status, while mods are paused) | Paused | waiting |

- **Origin line** under the name, always shown: *Made by you* or *Made by an agent*, from
  `created_by`. Mod text never fills it.
- **Toggle**: `mod_disable` when the mod is on. When it is off and approved, `mod_approve` with
  its hash (re-enable). When it is pending, the toggle becomes **Review…**, which opens the
  details: approving needs the capability list, so the toggle never approves.
- **⋯ menu**: Details, Reload, View init.lua, Revert, Disable (the same commands as Settings).
- **Errors.** The last error appears on one line in red, with "3 errors in a row: quarantined"
  when blamed.
- **Click** (anywhere outside the controls) runs the mod's open action (§3.4); the default is
  **Details**.

**Details** open as a drawer on wide windows and as a full page on narrow ones. It is the
detail from Settings, moved into a shared component `deckhand.mod_detail`: description, claim
and metric, capabilities (approved and requested), hash, errors, uses, last used, actions,
services (Part B), and the buttons. Settings › Safety › Mods and the Mods page both use this
component, so they cannot disagree.

**States**

| State | What shows |
|---|---|
| Empty | "No mods yet. A mod adds panels, palette actions or background services to Deckhand." **Browse examples** (opens `examples/mods` in a Markdown tab) · **Ask Atlas to make one** (opens Atlas with a prefilled prompt) · a link to GUIDE "Extensions & mods" |
| Loading | Skeleton cards until `atlas.mods` arrives |
| `mod_list` failed | One error card with the error and **Retry** |
| Needs approval | An amber border, the requested capabilities ("Requests: exec, service"), and **Review…** |
| Mods off or paused | The header bar from item 1 above; cards are dimmed but readable |
| Web and phone | One column. Approve, Enable, Reload, View init.lua and Revert are shown disabled with "At your Mac". Disable and Pause stay allowed, because they are `User` and safe. A card's open action is disabled with "At your Mac" when it would open a local page (§3.4) |

### 3.3 Data the page needs

| Datum | Exists? | Source |
|---|---|---|
| id, name, version, description, created_by, status, hold, hash, caps, pending caps, errors, last error, uses, last used, first seen, actions | yes | `Atlas_Wire_Mod` (`atlas_wire.odin:371`) |
| icon, accent, open action | **new** | `mod.toml` (§3.4) |
| Its services and their status | **new** | Part B, `services` state section |
| "needs you" count | yes | `mod_pending_count_fast` |

Nothing new goes into `get_state`. Mod-supplied text reaches only UI clients, as panels and bars
already do (prompt-injection isolation, `mod_surfaces.odin:11-13`).

### 3.4 `mod.toml` additions

Three optional flat keys. They are flat because the parser accepts only `[mod]`. An older Deckhand
refuses a mod that uses them ("unknown key"), which is acceptable: mods are local and updated with
the app. The approval hash already covers `mod.toml`, so changing any of these keys is a new
version to approve. A mod that does not use them keeps its hash.

| Key | Type | Validation | Default |
|---|---|---|---|
| `icon` | string | One name from the bundled icon set (`src/icons.odin`); any other value is refused | `puzzle` |
| `accent` | string | One of `accent`, `done`, `waiting`, `error`, `muted` (theme tokens; no hex, so contrast stays the theme's) | none |
| `open` | string | One of the forms below; anything else is refused at parse time | `details` |

`open` forms:

| Form | Click does | Rules |
|---|---|---|
| `details` | Opens the detail drawer | — |
| `action:<action_id>` | `mod.action{mod_id, action_id}`: the mod runs it under its own token | `action_id` matches `mod_id_ok`; the mod must have registered it, else the click falls back to Details with "This mod has no action <id> right now" |
| `panel:<panel_id>` | Shows the mod's global panel (`session_id = 0`) full size in the drawer | The panel must exist; same fallback |
| `page` | Shows the mod's own Lua component in the new slot `mods.page`, under a bundled header (§3.5) | The mod needs a `ui/` file that extends `mods.page`; display capability |
| `service:<name>` | Opens that service's `open` URL (Part B) in a browser tab | The service is declared by this mod, approved and running; if it is not running: "PR Dashboard's server is stopped" with **Start** |
| `url:<url>` | Opens the URL in a browser tab | **Loopback only**: `http` or `https`, host exactly `127.0.0.1`, `localhost` or `[::1]`, port 1024–65535, no `user:pass@`, ≤ 512 bytes |

**No external URLs in v1 (Q6).** A card that opened `https://github.com.example/login` in Deckhand's
shared browser profile would be a phishing tool with Deckhand's look. A mod that needs GitHub can
serve a local page that links there; the address field then shows the real host as usual. A
`url:` or `service:` open uses `browser_open` as the user, in the session on screen. If that is
Home or another machine's session, it uses the last of this Mac's sessions the user looked at, or
a new chat when none is open. This is the rule `machine_page.odin:17-20` already follows for
**Open web page…**.

### 3.5 Security of a card's click

- **The click is the user's, and the effect is the mod's.** `mod_open{mod_id}` is a `User`
  command. The core reads the open action from the **approved** manifest, never from the request,
  so a pending or drifted version cannot change where a click goes. A `mod` caller cannot send
  `mod_open` (it is added to `MOD_DENIED_COMMANDS`), so a mod cannot open tabs by "clicking"
  itself.
- **The label says where the click goes, in bundled words.** "Opens 127.0.0.1:8787 in a browser
  tab", "Runs Sync PRs", "Shows PR Dashboard's page". The mod's own text never makes up this
  label.
- **Origin labels.** A browser tab that a card opened carries the tab origin "Opened by mod PR
  Dashboard" (the existing `origin_label` native node, docs/UI-API.md "Protected host
  boundaries"). A `page` open draws the mod's component under a bundled header: "PR Dashboard ·
  mod · made by you". The header is an `origin_label` node, which no mod file can place.
- **Loopback trust.** Any program of the user's can listen on loopback, and the URL alone does
  not prove that the mod's own server answers. `service:` is therefore preferred: Deckhand
  checks that the declared port is held by **that service's process group** before it opens the
  tab. Otherwise it shows "Port 8787 is answered by another program" and opens nothing.
  `page_listener_owned` (`machine_page.odin:403`) does the same check, and the code should be shared.
  A plain `url:` open makes no such check, and its label says "localhost page" without naming
  the mod's server.
- **Rate limit.** A card opens at most one tab per click, and while a tab it opened is still
  loading, another click on that card focuses the tab instead.

### 3.6 Parity and docs

| UI | Command |
|---|---|
| Open the Mods page | `set_left_tab{tab:"mods"}` (new enum value) |
| Click a card | `mod_open{mod_id}` (new) |
| Toggle, Approve, Disable, Revert, Reload, Check | existing `mod_approve`, `mod_disable`, `mod_revert`, `mod_reload`, `mod_check` |
| Filter and search | view state only (not a command, as the jobs filter is) |

GUIDE.md: a new section "The Mods page" under "Extensions & mods". The Settings paragraph
shrinks to the switches. "Mods and capabilities" gains `icon`, `accent`, `open` and `mod_open`.
The Bridge list at GUIDE.md:76 gains **Mods** and **Services**. UI-API.md documents the
`mods.page` slot. PROTOCOL.md documents `mod_open`. `src/docs_test.odin` will fail until all of
this is written.

---

## 4. Part B: services

### 4.1 Terms

- **Service**: a program that Deckhand starts, watches and starts again by policy. It has no tab.
  It runs as the user.
- **Spec**: what was approved: the command, folder, environment names, ports and policies. It has
  a **spec hash**.
- **Owner**: who the service belongs to. One of: *you* (the user), *a project*, *a mod*, or *a
  session* (a temporary service, §4.6).
- **Supervisor**: the code that applies the policy. It lives in the core (§4.4).
- **Login agent**: the launchd (macOS) or systemd (Linux) entry that starts Deckhand's core at
  login with no window. M5 and services share it.

### 4.2 Data model

A spec is a flat TOML file. It is parsed by the same strict line parser as `mod.toml`, and
unknown keys are refused.

| Key | Type | Rules | Default |
|---|---|---|---|
| `name` | string | ≤ 80, one line, sanitized | required |
| `description` | string | ≤ 512, sanitized | "" |
| `argv` | string array | `argv[0]` an absolute path or a name found on the job PATH; ≤ 64 items, ≤ 16 KiB in all | `argv` or `cmd` |
| `cmd` | string | Run through the login shell (`shell_script_argv`, as `mod_exec` does); ≤ 4 KiB | |
| `cwd` | string | Absolute, `~/…`, or relative to the owner's folder (the mod's folder, the project's folder); must exist; never through a symlink out of a mod folder | the owner's folder, else `~` |
| `env` | string array | `NAME=value`, ≤ 64. **Treated as secret**: values are never logged, never put in events, and shown only to the local UI | [] |
| `pass_env` | string array | Names passed from Deckhand's login environment, as `script_env` does for jobs (docs/ATLAS.md §3.7). Values are never stored or shown, and are cut out of logs shown to agents. `DECKHAND_*` and `PI_DESK_*` are refused | [] |
| `ports` | int array | ≤ 8, each 1024–65535. They are declared, not enforced: Deckhand checks them, it does not bind them | [] |
| `open` | string | A loopback URL whose port is in `ports` (§3.4 rules) | "" |
| `health` | string | `tcp:<port>` or `http://127.0.0.1:<port>/path` with the port in `ports` | none |
| `restart` | string | `always`, `on-failure` or `never` | `on-failure` |
| `start` | string | `login` (at login, through the login agent, §4.5), `deckhand` (whenever Deckhand's core runs) or `manual` | `deckhand` |
| `stop_signal` | string | `TERM`, `INT` or `HUP` | `TERM` |
| `stop_grace_s` | int | 1–60 | 10 |
| `log_max_mb` | int | 1–100 per file; 3 files kept | 10 |
| `max_memory_mb` | int | 64–65536; over it means a restart with reason "memory limit" | none |
| `nice` | int | 0–19 | 0 |
| `pin` | string array | Files (relative to `cwd`, ≤ 32, ≤ 8 MiB in all) hashed into the spec, so editing them makes a new version to approve (Q9) | [] |

**Where specs live**

- The user's and approved agent services: `<data dir>/services/<id>/service.toml`.
- A mod's services: `<mod dir>/services/<name>.toml`. Their bytes join the mod's approval hash as
  a new optional segment, `"\x00services\x00" || src`, only when the folder has files. A mod with
  no `services/` folder keeps its hash, as `ui/` did (`mod_host.odin:193`).
- Ids are owner-qualified: `u/<name>`, `m/<mod_id>/<name>`, `p/<project_id>/<name>`,
  `s/<session_id>/<name>`. Each name part matches `mod_id_ok`.

**Spec hash**: SHA-256 of `"deckhand-service-v1\x00" || len(toml) || ":" || toml || ("\x00pin\x00" ||
sorted (path, sha256) pairs)`.

**Registry**: `<data dir>/services.json` (0600, atomic writes) holds, for each id: approved hash,
pending hash, enabled, owner, created_by, proposed_by (caller and session), approved_at, and
counters. Runtime state (status, pid, restarts) is not saved there. The holder's `tokens.json`
entry for the terminal holds it: `kind:"service"`, `service:<id>`, `hash:<spec hash it runs>`, so a
new core can claim the terminal (§4.4).

**Limits**: at most 32 persistent services per machine, 4 per mod, and 8 temporary per session.
Logs are capped at 512 MiB across all services; past the cap, the oldest rotated files go first.

### 4.3 Lifecycle

```
             approve(h)                 start / start policy
 Pending ─────────────────▶ Stopped ───────────────────────▶ Starting ──health ok or 3 s up──▶ Running
   ▲  │ reject                ▲  ▲                              │  ▲                              │ │
   │  ▼                       │  │ stop done / never-policy exit │  │ backoff due                  │ │ health fails ×3
 (deleted)                    │  └──────── Stopping ◀── stop ───┼──┼───────────── stop ──────────┘ ▼
   │                          │                                 │  │                          Unhealthy
   │ spec changes             │ user Start / Reset             exit │                            │ (restart policy)
   └── (new hash: pending; ── Failed ◀── crash loop, spawn       ▼  │                            ▼
        approved one runs on)          error, port in use   Backoff ┘◀──────── exit (policy says restart)
```

| State | Meaning | Live process? |
|---|---|---|
| `pending` | A spec waits for approval, and no approved version exists | no |
| `stopped` | Approved; not running (manual start, stopped by the user, or `restart=never` and it exited) | no |
| `starting` | Spawned; waiting for its health check, or 3 s alive when it has none | yes |
| `running` | Up and healthy | yes |
| `unhealthy` | Up, and the last 3 health checks failed | yes |
| `backoff` | Exited; a restart is due at `next_start` | no |
| `stopping` | The stop signal was sent; waiting up to `stop_grace_s`, then `SIGKILL` to the group | yes |
| `failed` | Held until the user acts: a crash loop, a spawn error, a port in use, a missing `cwd` | no |

`disabled` is a flag, not a state: a disabled service is `stopped` and no start policy applies.

**Rules**

- **Stop wins.** A stop clears any pending restart. Nothing starts again until the user (or an
  allowed caller) sends Start. This holds across core restarts, because `services.json` saves
  `stopped_by_user`.
- **Restart backoff**: 1 s, 2 s, 4 s … doubling up to 5 min. The count resets after 10 min in
  `running`.
- **Crash loop**: 5 starts within 10 min that never stayed 60 s in `running` lead to `failed`
  ("keeps exiting: code 1"). The bell rings, as for a job that needs you, with **Restart** and
  **Logs**. `restart=always` gives no exemption.
- **`on-failure`**: restart on a non-zero exit, a signal, a failed health check (with `health`
  set), or the memory limit. **`always`**: also restart on a zero exit. **`never`**: go to
  `stopped`.
- **Health**: a TCP connect, or an HTTP GET that expects any 2xx or 3xx status. Checks run every
  30 s with a 5 s timeout, on a worker thread, never on the main loop. They start after the
  first success or after 30 s in `starting`. Three failures in a row mean `unhealthy`, which
  counts as a failure for `on-failure` and `always`.
- **Stop**: `SIGNAL{stop_signal, target:"pgroup"}`, then `SIGKILL` to the group after
  `stop_grace_s`. The holder already offers both targets (`holder.odin:766-768`). A **Restart**
  is a stop then a start, and does not count toward the crash loop.
- **Port check before start**: for each declared port, a connect to 127.0.0.1. If something
  answers and it is not this service's own group (§3.5), the service goes to `failed` with
  `port_in_use` ("Port 8787 is in use by another program"). Deckhand never kills a process it did
  not start. Two specs that declare the same port are refused when proposed or approved.
- **Daemonizing programs.** A service must stay in the foreground, as with systemd's
  `Type=simple`. A main process that exits 0 within 3 s while its declared port still answers
  sets `failed` with "It started a background copy of itself and exited. Run it in the
  foreground (for example `--no-daemon`)." Deckhand does not chase it.
- **An approved version keeps running.** When a spec changes (a new hash), the version that runs
  keeps running. The new one waits as `pending_hash`. On approval, Deckhand restarts the service
  on the new spec. This is the rule mods follow.

### 4.4 Where the supervisor runs (recommendation: core policy, holder processes)

| Option | Survives core crash and update | Reboot | Holder change | Cost and risk |
|---|---|---|---|---|
| **A. Holder terminal per service; policy in the core** (recommended) | yes: the holder keeps the PTY child; the next core claims it from `tokens.json` | via the login agent | **none**: `SPAWN` and `SIGNAL` exist and are not frozen; no `HOLDER_REV` bump | PTY merges stdout and stderr, and colours reach the log (stripped for display). While no core is attached, output queues up to 8 MiB, then the service blocks on write (`QUEUE_CAP`). The holder must run: with **Keep sessions running** off, services run in the core and stop with it, and the page says so |
| B. New helper `deckhand-svcd` (a fourth process) | yes | via the login agent | none | A new wire, new trust checks, a new upgrade and keeper path: the hardest parts of plans/background-core.md §5 and §7.3, again |
| C. Policy in the holder | yes | via the login agent | **large**: new kinds, policy, timers and health checks in the holder; `HOLDER_REV` bumps for every policy tweak | Breaks "no parsing or policy" (§3 of the background-core design); a bug there takes every session down |
| D. A launchd LaunchAgent per service (`KeepAlive`) | yes, even with Deckhand gone | native | none | Writes `~/Library/LaunchAgents` (never done today), one Background Items notice per service, orphans when Deckhand is removed, secrets in plists, no health or port check, a different design on Linux |
| E. Core children (`posix_spawn`, own group, logs to a file), adopted by pid and start time with kqueue `NOTE_EXIT` after a core restart | yes, if logs go to files, not pipes | via the login agent | none | New adoption code that the holder already has; a non-child cannot be `waitpid`ed (the keeper's "degraded" mode, background-core §7.3 step 6) |

**Recommendation: A.** Today's code already has everything A needs (spawn, signal, re-attach after
a core crash, survive a holder upgrade), and the holder upgrade is tested. The core gains one
module, `src/core/services.odin`, holding the spec parser, the state machine, `services_check()`
and the tick. It also gains `services_run.odin` (spawn, logs, health worker). The holder sees a
terminal like any other and never learns what a service is.

What A needs from the core:

- **Spawn**: `holder_spawn(argv, cwd, env, 200, 50, 0, 0)` (`holder_client.odin:902`). `argv` is
  `[<serve bin>, "svc-run", "--nice", N, "--nofile", 4096, "--", ...]`: a tiny `svc-run`
  subcommand in `deckhand-core-serve` sets the rlimits and `nice`, then `execvp`s the program.
  Limits need no holder change this way. Once the exec happens, the shim no longer pins the core
  version folder.
- **Logs**: the core appends each `OUTPUT` frame to `<data dir>/services/<id>/logs/current.log`
  (0600). Files rotate at `log_max_mb`, 3 are kept. The core writes a line when a service starts
  or exits ("— started pid 4121 (spec 3f2a…)", "— exited 1 after 2 m"). After a core restart, the
  `TAIL` covers the gap (the last 1 MiB). Output past the tail is lost and a line says so
  ("— N bytes not logged while Deckhand Core was down").
- **Claim after a restart**: `WELCOME` lists the terminals, and `tokens.json` entries with
  `kind:"service"` map them back to service ids. If the running hash differs from the approved
  hash (it was approved while the core was down), the service is restarted on the approved spec.
  A service terminal with no registry entry (the service was deleted while the core was down) is
  stopped.
- **Idle**: a new `Idle_Facts.service`: an enabled service that is running or due to start keeps
  the core up, as a job schedule does. The holder stays up while its terminals run, as today.
- **Holder lost** (crash, or replaced at login): its terminals are gone. Every service that was
  running goes to `backoff` (attempt 1) and starts again in the new holder (or in the core, as tab
  processes do meanwhile).
- **Core crash-looping** (the supervisor gave up after `SUP_MAX_FAILURES`): services keep running
  in the holder with no supervisor and no restarts until a core is back. The Services page says
  so when it reconnects.

### 4.5 Reboot, quit and what survives what

**The login agent (shared with M5).** A launchd agent with `RunAtLoad`, no `KeepAlive`, and
`LimitLoadToSessionType=Aqua`. It runs `deckhand-core-serve launch --login`. That runs today's
launcher (unique label, ready check), so the core never descends from the agent, then exits. The
core starts with no window. If no enabled service has `start=login` and no job has a schedule, it
exits at once.

- **How it is installed:** `SMAppService.agent(plistName:)`, with the plist inside the bundle
  (`Contents/Library/LaunchAgents/dev.deckhand.login.plist`). macOS shows it in System Settings ›
  General › Login Items, where the user can turn it off. It goes away with the app. **Spike S1**
  first (§6): does registration work for "Deckhand Self-Signed" builds on macOS 14, 15 and 26, and
  what does the user see? The fallback is a plain plist in `~/Library/LaunchAgents`, written only
  after the user agrees and removed when the setting goes off.
- **Off by default.** The first time the user approves a service with `start=login` (or a job
  schedule, under M5), Deckhand asks: "Start Deckhand's background core when you log in? It runs
  N services and your scheduled jobs. You can turn this off in Settings or in System Settings ›
  Login Items." The answers are **Turn On** and **Not Now**. With Not Now, `start=login` services
  start the next time Deckhand opens. The service card shows that.
- **Settings › Sessions & files**: a **Start at login** switch (`set_login_agent`, `User_Here`).
  It shows its status: On; Off; Needs approval in System Settings (**Open Login Items**); Not
  available in this build.
- **Linux (another machine's core):** `systemctl --user enable deckhand-core`. Starting at boot
  without a login needs linger, which stays the user's choice, as it is today (`launch_linux.odin`).

**What survives what**

| Event | Services |
|---|---|
| ⌘Q or closing the window | Keep running |
| Update (core handover, holder re-exec) | Keep running: same pid, no restart |
| Core crash | Keep running in the holder; the relaunched core claims them |
| Holder crash or replacement | End; started again per policy (counted as one restart) |
| **Quit Deckhand and Stop All Sessions…** | **Stop** (Q1). The confirmation lists them: "Stops 4 sessions and 2 services". They start again at the next core start, if their start policy says so |
| Logout, restart of the Mac | Stop. At the next login: `start=login` services start through the login agent if it is on; otherwise when Deckhand opens |
| The core idles out | It cannot while an enabled service runs or is due |
| A mod is disabled, quarantined, reverted or deleted | Its services stop and do not start again until it runs |
| A session closes | Its temporary services stop (§4.6) |
| A project is removed | Its services stop and are kept, disabled, until deleted |
| Restart without mods | Mod services stop. User and project services keep running |

### 4.6 Ownership and authority

Callers follow `Caller_Kind` (`src/core/commands.odin:1063`) and "branch on the caller for
authority" (AGENTS.md).

| Action | Local user (`ui`) | Paired browser (`ui` + `web`) | Hub (another machine viewing this one) | Atlas (`control`) | A tab's agent (pi, Claude, Codex) | Job run | Mod (`service` cap) |
|---|---|---|---|---|---|---|---|
| List, status, logs | all | all | all | all | its project's, its session's, and the user's without secrets | list only | its own |
| Create persistent (`service_propose`) | approved at once | pending | refused | pending | pending (owner: its project) | refused | none: declared in its files |
| Create temporary | yes | no | no | yes | yes, in its own session, **no approval** | no | no |
| Approve, reject, keep (temporary to persistent) | yes (`User_Here`) | no ("At your Mac") | no | no | no | no | no |
| Start, stop, restart | all | all | all | all | its project's and its session's | no | its own |
| Enable, disable | yes | disable only | no | disable only | no | no | no |
| Edit the spec | the user's own; an edit becomes pending only when made by others | no | no | propose a new version | propose a new version of its project's | no | a new mod version |
| Delete | yes, asks first (`Delete` class) | no | no | pending ones it made | pending ones it made | no | no |

**Why temporary services need no approval.** An agent can already run `npm run dev &` from its
own shell. The real risk is **persistence**: a program that starts at login and restarts forever
after the agent is gone. A temporary service runs with the agent's own authority. It is
`start=manual`, it has no login start, it is never started again after a core restart, and it
stops when its session closes. Deckhand adds a status, logs and a port check, and nothing more.
Clicking **Keep** on the card turns it into a persistent service. That click is the user's
approval of the hash shown on the card (Q4).

**Approvals.** A pending service appears in Atlas's **Inbox** and rings the bell. Its card shows
the exact `argv` or `cmd`, the folder, the literal `env` names (values hidden until **Show**), the
`pass_env` names, ports, policies, owner and who proposed it ("pi in pr-tools · session 12"), and
"Runs this program on this Mac, also at login" for `start=login`. Every new version waits for
approval on every Safety Dial setting, as exec mods do. The ledger records each approval, as it
does for mods.

**Mods.** A new capability, `service`: the mod may declare services in `services/*.toml` and
start, stop, restart and read logs of its own services. It does **not** grant `mod_exec`. A fixed,
hashed command line is narrower than "run any command" (Q5). The card warning reads "Runs a
background program on this Mac". A mod's services are approved with the mod, as one hash and one
**Approve**.

**Approval covers the command, not the program's files.** `node server.js` stays approved after
someone edits `server.js`. `pin` closes that gap for the files listed (Q9). The approval card
warns "Program files are not pinned" when `argv` points into a folder that agents can write (a
project folder or a mod folder) and nothing is pinned.

### 4.7 Secrets, logs and privacy

- Deckhand stores **no secret values** in v1. Literal `env` values sit in `service.toml` (0600)
  and are treated as secrets everywhere: never logged, never in events or `get_state`, and shown
  to the local UI on **Show** only. Credentials should come by `pass_env` from the login
  environment, or from the program's own store (for example `gh auth`'s Keychain entry). Keychain
  references (`keychain:<service>/<account>`) can come later if users ask (not planned).
- Logs: 0600 files under `<data dir>/services/<id>/logs/`, at most 3 × `log_max_mb` each and
  512 MiB in all. They are never sent off the Mac, except to the user's paired browser. A paired
  browser already sees terminal output.
- When agents and mods read logs (`service_logs`), Deckhand applies `redact_secrets`, cuts out
  `pass_env` and `env` values (each value, and each line of a value of several lines, at least
  4 bytes, as `script_env` does), and caps the reply at 256 KiB. The local UI shows raw bytes with
  colours stripped.
- The command log has one line per start and exit, with the command redacted, as
  `mod_exec_one_line` does. It never contains the output.

### 4.8 How agents find and use services

- `service_list` gives id, name, owner, status, ports, `open` URL, health, restarts and the last
  exit. With `{id}` it also gives the spec (with `env` values hidden). It is in every agent's
  command mirror: `integrations/pi/lib/commands.ts`, the Claude plugin's `deckhand service …`, and
  Codex's MCP tools.
- `service.changed` events (with `read_state`): status changes, restarts, `failed`. An agent
  that started a temporary dev server can wait for `running` instead of sleeping.
- The text agents see (tool descriptions): "To keep a server running beyond your turn, use
  `service_propose` with `temporary: true` (no approval; stops with this session). To keep it
  after this session or at login, propose without `temporary`; the user approves."
- `browser_open` on a service's `open` URL works as it does today, because the URL is loopback.

### 4.9 UI

- **Services** in the Bridge navigation, under **Mods**. Its badge shows the number running, and
  a red dot when one has failed.
- **The Services page** (left tab `services`) uses the same centred card grid. Cards are grouped
  by machine (this Mac first), then ordered: failed, unhealthy, running, stopped, pending.

```
┌──────────────────────────────────────────────┐
│ ● Running   PR dashboard              :8787  │
│ m/pr-dash/server · mod PR Dashboard          │  ← id · owner (a link to the mod's card)
│ up 3 d · 2 restarts · last exit 1 (Dec 14)   │
│ [Open ↗] [Logs] [Restart] [Stop]          ⋯  │  ← ⋯: Disable, Edit…, Show spec, Delete…
└──────────────────────────────────────────────┘
```

- **Logs** opens a drawer that follows the log live: `service_logs{since}` once a second while
  the drawer is open. It has **Pause**, **Copy**, **Reveal log file** and a search field.
- **Pending** cards show the approval card (§4.6) with **Approve** and **Reject…**. On the web
  they show "At your Mac".
- **Temporary** cards say "Temporary · stops with <session title>" and offer **Keep…**.
- **The Inspector**: a session's Inspector lists the services its project and session own,
  under **Background**, beside background shells, each with a status dot and **Open**.
- **Empty page**: "No services. A service keeps a program like a local web server running, even
  after a restart of your Mac." **New service…** opens a form with name, command, folder, ports,
  open URL, restart and start. The form fills a `service.toml`, and the user's own service is
  approved when saved.
- **Sidebar presence** is only the navigation badge. No per-service rows: the Bridge stays a
  list of sessions.

### 4.10 Relation to other things that run

| Thing | Lifetime | Relation to services |
|---|---|---|
| Shell tab | Its tab; restarts fresh | **Run as service…** in a shell tab's ⋯ (later): turns its current foreground command into a spec draft |
| pi background shell | The agent's turn or process | Agents are told to propose a temporary service when the server must outlive the turn |
| App tab (`apps.json`) | The window | Unchanged; an app draws into a tab, a service has no tab |
| Job | One bounded run | Unchanged; a job may read services (`service_list`) but not create them |
| Dry Dock | A workspace | A dock is a project, so its services are project services with `cwd` in the dock; removing the dock stops them |
| `mod_exec` | Up to 24 h, ends on update | Unchanged, for short commands. A mod that ran a server with `exec` should declare a service |

### 4.11 Other machines

Each core supervises its own services. The hub shows another machine's services on the Services
page under the machine's name, through the machine mirror (as `machine_jobs` does). In v1 the hub
can start, stop and restart them and read their logs. Creating and approving them happens on
that machine (Q10). **Open ↗** on another machine's service reuses **Open web page…**: an ssh
forward of its own, loopback to loopback (`src/core/machine_page.odin`).

### 4.12 Worked example: the user's PR dashboard mod

Today (we assume `deck.exec` from `init.lua`): the server dies after at most 24 h, on every
update, on Stop All, at reboot, and when the mod reloads. After a core crash it is reaped, and the
mod starts paused. Its output arrives only when it ends.

After (P5):

```
<data dir>/mods/pr-dash/
  mod.toml
  init.lua               -- optional: a panel with PR counts read from the server's JSON API, a "Sync now" action
  services/server.toml
  server/…               -- the user's existing server code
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
health = "http://127.0.0.1:8787/healthz"
restart = "on-failure"
start = "login"
pin = ["server/index.js"]
```

Steps: remove the `deck.exec` call from `init.lua`, add the two files, and choose **Approve** on
the card. Approving shows one card listing the mod's capabilities and the service spec. Deckhand
then asks once to turn on **Start at login**. The card says "Opens 127.0.0.1:8787 in a browser
tab", and clicking it opens the dashboard beside the user's work. The server keeps running
through updates and window closes. It comes back after a reboot. When it crashes, it restarts
with backoff, and the bell rings if it keeps crashing. We ship this as
`examples/mods/pr-dashboard/` with a small Python stand-in server, so scenes and the example
start no real GitHub client.

---

## 5. API changes (each needs the user's approval)

| # | Change | Kind | Phase |
|---|---|---|---|
| A1 | `Left_Tab` gains `mods` and `services` (`set_left_tab` names) | state and command enum, grow-only (`released-v1.json`) | P1, P3 |
| A2 | `mod.toml` keys `icon`, `accent`, `open` | mod manifest | P2 |
| A3 | `mod_open{mod_id}`, `who = .User`; in `MOD_DENIED_COMMANDS` | command | P2 |
| A4 | UI slot `mods.page` (a mod's own page, shown only for its provider) | Lua UI API (UI-API.md) | P2 |
| A5 | `Atlas_Wire_Mod` gains `icon`, `accent`, `open`, `services` | window wire | P2, P5 |
| B1 | `service_list{id?, machine?}` (Query; scoped per §4.6) | command | P3 |
| B2 | `service_logs{id, since?, max_bytes?}` (Anyone and Own_Session; redacted for non-UI callers) | command | P3 |
| B3 | `service_start`, `service_stop`, `service_restart` `{id}` (Anyone and Own_Session, owner rules) | commands | P3 |
| B4 | `service_save{id?, toml}` (User: create or edit your own, approved on save) | command | P3 |
| B5 | `service_enable{id, enabled}` (User; `enabled:true` is `User_Here`) | command | P3 |
| B6 | `service_delete{id, confirm?}` (User, `Delete` class; proposers: their own pending ones) | command | P3 |
| B7 | `service_propose{name, argv?\|cmd?, cwd?, env?, pass_env?, ports?, open?, health?, restart?, start?, temporary?, why?}` (Anyone and Own_Session) | command | P4 |
| B8 | `service_approve{id, hash}`, `service_reject{id}`, `service_keep{id, hash}` (`User_Here`) | commands | P4 |
| B9 | `set_login_agent{on}` (`User_Here`); state `settings.login_agent {on, status}` | command and state | P6 |
| B10 | State section `services`: `[{id, name, owner{kind,id}, machine, status, health, ports, open, pid?, started_at, restarts, last_exit{code,signal,at}, hash, pending_hash, enabled, start, restart, temporary, session?}]`; `env` values never | state (replica and web) | P3 |
| B11 | Event `service.changed{id, status, health, restarts, last_exit}` | event | P3 |
| B12 | `Mod_Cap.Service` (wire name `service`); mapped to `service_list`, `service_logs`, `service_start`, `service_stop`, `service_restart` for its own services | capability | P5 |
| B13 | Mod hash gains the optional `services` segment (no change for mods without it) | mod approval | P5 |
| B14 | `Idle_Facts.service` | internal | P3 |
| B15 | `tokens.json` terminal `kind:"service"` with `service` and `hash` | persisted file (HMAC'd), grow-only | P3 |
| B16 | `<data dir>/services.json`, `<data dir>/services/<id>/…` | persisted files | P3 |
| B17 | `deckhand-core-serve svc-run` and `launch --login` subcommands | binaries | P3, P6 |
| B18 | The login agent plist in the bundle (or `~/Library/LaunchAgents`, by S1) | install | P6 |
| B19 | pi, Claude and Codex integration tools: `service_list`, `service_logs`, `service_propose`, `service_restart` | integrations | P4 |
| — | **Holder wire, `src/holder`, `src/trust`: no change. No `HOLDER_REV` bump.** | — | — |

---

## 6. Phases

Each phase ships on its own. Mods come first. Each phase follows AGENTS.md: `./build.sh test`,
`./build.sh scenes --changed`, and `cd web && npm run check` when `web/` changes. GUIDE.md is
updated in the same branch. No scene starts a real pi, Claude or Codex: the scenes use a stand-in
HTTP server (`python3 -m http.server` or a small script under `tests/`).

**S1. Spike: the login agent (1–2 days, throwaway).** Register an `SMAppService.agent` from a
self-signed build on macOS 14, 15 and 26. Record what the user sees, its status after a reboot,
`launchctl print`, and what happens when the app moves. The spike decides between B18's two
forms, before P6. Its findings are folded into §4.5.

**P1. Mods page, read-only data (S).** Navigation entry, left tab `mods`, `deckhand.mods`, the
shared `deckhand.mod_detail` component, the Settings list replaced by the link, palette **Show
mods**.
- Tests:
  - The status mapping swept over every `Mod_Status` × hold × paused × master switch, checked
    against a table.
  - Metamorphic tests: the card count equals `mod_list`'s count; filter **All** is the identity;
    the **Needs you** cards are a subset; ordering is stable under permutation of the input.
  - `layout_audit` at 4 widths and on the phone profile.
  - The authority matrix for the toggle on web (Disable allowed, Enable refused).
  - Scene `mods-page.txt`: two example mods, one pending; approve one from its card; toggle the
    other.
- Docs: GUIDE "The Mods page", Bridge list, Settings paragraph.
- Risk: users who used the Settings list. The link and the palette entry cover that.

**P2. A card's click (S–M).** `icon`, `accent` and `open` (except `service:`), `mod_open`, the
`mods.page` slot, origin labels.
- Tests:
  - A parser sweep of generated `open` values, about 2,000 forms: schemes, hosts, ports, userinfo,
    IPv6, encodings, length edges. Each is checked against a small reference predicate.
  - A golden test: old mods' hashes do not change.
  - `authority_matrix_test` gains `mod_open` for every `Caller_Kind` (a mod caller is refused).
  - A drifted or pending manifest never changes the target. This is shown with a deliberate fault:
    read the open action from the candidate, and the test fails.
  - Scene `mods-open.txt`: `action:`, `panel:`, `page`, `url:` against a stand-in server.
- Docs: GUIDE, UI-API (slot), PROTOCOL.

**P3. Services core, user-owned only (M–L).** `services.odin` (parser, state machine,
`services_check()`), `services_run.odin` (holder spawn, logs, rotation, port check, health
worker), `svc-run`, commands B1–B6, state B10, event B11, idle B14, `tokens.json` B15, Services
page, logs drawer, the Stop All dialog.
- Invariants in `services_check()`, run after every command in tests and scenes:
  1. At most one live process per id.
  2. A live process runs an approved hash.
  3. No timer unless the state is `backoff`.
  4. A stopped-by-user service has no timer.
  5. Declared ports are unique among enabled services.
  6. The counts stay within §4.2's limits.
  7. A temporary service's session exists.
- Exhaustive tests: 2 services sharing a port, every sequence of depth 4 over {start, stop,
  restart, exit 0, exit 1, health fail, timer, core restart, holder lost, approve new hash,
  disable}. After each step, run `services_check()` and compare with a tiny reference twin.
  Count the "sometimes" branches (backoff reached, crash loop, port refusal, claim after a core
  restart, stop beating a due restart) and require each to be above zero.
- **Formal (AGENTS.md rule 7):** `tests/formal/quint/service_supervisor.qnt`, about 200 lines. It
  models the core crash and handover, holder claim, stop and restart races, and approval while
  the core is down. Invariants: no double start after a claim; stop wins; an unapproved hash
  never runs. ITF traces are replayed against the real transition function in
  `src/core/formal_itf_replay_test.odin`, with negative-control mutants.
- Scenes:
  - `services-basic.txt`: create, start, health, crash loop to `failed`, port in use, logs.
  - `services-handover.txt`: `kill -9` the core, then an update handover. The same pid continues,
    and no second start happens.
  - `services-stopall.txt`.
  - `services-holder-lost.txt`.
- Docs: GUIDE "Services", "How Deckhand runs" (the survival table), PERSISTENCE.md (files,
  `tokens.json` kind), PROTOCOL.md, DEVELOPING source map.
- Risks: PTY quirks for some servers; output lost past the 1 MiB tail while no core is attached.
  Both are stated in the GUIDE.

**P4. Agents and approvals (M).** `service_propose`, temporary services, approve, reject and keep,
Inbox cards, bell, integration tools (B19), tool descriptions.
- Tests:
  - The authority matrix over every caller for every `service_*` command (§4.6 as a table test).
  - A proposal is refused unchanged when it fails validation, with nothing written.
  - Temporary services stop with their session. This is checked in the exhaustive test as a
    third object (a session).
  - Scene with a control caller standing in for an agent: propose, approve, run, a new version
    pending while the old one runs.
- Docs: GUIDE, ATLAS.md (Inbox), HARNESSES.md (tools).

**P5. Mod services and the example (M).** `Mod_Cap.Service`, the `services/` hash segment, `open =
"service:…"`, cards linking mod ↔ service, `examples/mods/pr-dashboard/`.
- Tests:
  - A hash golden for mods without `services/`.
  - Drift in `services/*.toml` or a pinned file shows as `Out_Of_Band` and stops nothing until
    re-approval (the approved version keeps running).
  - The mod lifecycle stops its services: an exhaustive test over {disable, revert, blame,
    restart without mods} × service states.
  - The listener-owner check for `service:` opens.
- Docs: GUIDE "Mods and capabilities", the example's README.

**P6. Start at login (M; also delivers M5's login agent).** B9, B17 `launch --login`, B18, the
first-time prompt, Settings switch, Linux `enable`.
- Tests:
  - A plist content unit test.
  - `launch --login` in test mode with only manual services exits at once; with a `start=login`
    service, it starts it.
  - A nightly check on a self-signed build: register, log out and back in by hand per release
    checklist.
- Docs: GUIDE, ROADMAP (M5 row), PERSISTENCE.
- Risk: the Login Items UX; behaviour under self-signing (S1).

**P7. Later, each on its own.** HTTP health details, memory limit, other machines' services on
the hub (§4.11), Inspector **Background** rows, **Run as service…** from a shell tab, **Attach in
a tab** (a terminal view of a running service), a "reachable from your network" warning when a
service listens beyond loopback.

---

## 7. Open questions for the user

| # | Question | Recommendation |
|---|---|---|
| Q1 | Should **Quit Deckhand and Stop All Sessions…** also stop services? | **Yes**, and its dialog lists them. "Stop All" should mean everything. Services with `start=login` or `deckhand` come back at the next core start |
| Q2 | Where should services run: holder terminals with core policy (A), or a new helper process (B)? | **A**: no holder change, and it reuses tested crash, update and claim paths |
| Q3 | How should services start at login? | **SMAppService agent** if S1 shows it works on self-signed builds, else a `~/Library/LaunchAgents` plist. Off by default; offered the first time a `start=login` service is approved; one switch shared with M5's jobs |
| Q4 | May an agent start a **temporary** service (its session only, never at login) without approval? | **Yes**. It could run the same program from its shell. Persistence, at login or beyond the session, always needs approval |
| Q5 | Should a mod's services need a new `service` capability, or reuse `exec`? | **A new `service` capability**: a fixed, approved command is narrower than "run any command" |
| Q6 | What can a card's click open? | **Details, its action, its panel, its page, its service, or a loopback URL.** No external URLs in v1, to avoid phishing in Deckhand's shared browser profile |
| Q7 | Where does **Open ↗** put the browser tab? | The session on screen, else the last of this Mac's sessions you looked at, else a new chat. This is the rule **Open web page…** follows today |
| Q8 | Keep the mods list in Settings too? | **No**: Settings keeps the switches and links to the Mods page, so there is one list |
| Q9 | Should approval pin the program's files (`pin`)? | **Optional**, with a warning on the approval card when a program in an agent-writable folder is not pinned |
| Q10 | Services on other machines in v1? | **Listed and controlled from the hub** (start, stop, restart, logs, open). Creating and approving happen on that machine. Remote creation comes later |
| Q11 | The name | **Services** (not "daemons" or "background programs"): it is what the user will search for |
| Q12 | Should projects declare services in a file (like `.deckhand/apps.json`)? | **Not in v1.** Any agent that can write the project can write such a file, and a declared service that starts at login is the persistence we gate. Revisit with approval-by-hash if wanted |

---

## 8. Alternatives considered and rejected

- **A launchd LaunchAgent per service (`KeepAlive`).** This is the most native option, and it
  survives Deckhand's removal, but that last part is a bug, not a feature. It writes one plist per
  service into `~/Library/LaunchAgents`, which Deckhand never does. macOS shows a Background Items
  notice for each one. Removing Deckhand leaves them behind. Secrets end up in plists. There is no
  health check, port check, approval or log rotation. Linux would need a separate design. Kept as
  the fallback only for the one login agent (S1).
- **A new supervisor process (`deckhand-svcd`).** It would repeat the holder's hardest work (trust
  checks, an upgrade keeper, a wire) for no gain over option A.
- **Policy inside the holder.** It breaks the holder's "no policy" rule. Every tweak would need a
  `HOLDER_REV` bump, and a bug there would end every session.
- **Core children adopted with kqueue after a restart (option E).** It works, but it rebuilds
  adoption that the holder already has, and it leaves services "degraded" (no `waitpid`) after
  every core restart. It stays the fallback if PTYs prove wrong for some servers. A non-PTY
  `SPAWN` would then be a holder change with a `HOLDER_REV` bump.
- **Longer `mod_exec` timeouts, or exec that survives the core.** No restart policy, no live logs,
  and it gives `exec` (any command) to a mod that needs one fixed command.
- **Servers in shell tabs, made "sticky".** Tabs are for working, and a restored shell starts
  fresh by design. A second meaning for shell tabs would surprise users.
- **Docker or Compose.** A heavy dependency for running `node server.js`; users who want it can
  make Docker the service's command.
- **Mods drawing their whole card in Lua.** It is spoofable: a card could look like an approval
  or like another mod. The card stays bundled, and a mod's own UI lives in `mods.page` under a
  bundled origin header.
- **Leaving mods in Settings and adding a search entry.** The user looked and did not find them.
  What is installed and running belongs in the main navigation.
