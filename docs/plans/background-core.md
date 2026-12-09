# Deckhand background core and remote machines: design

> **Historical design record, not current documentation.** Kept for its reasoning and
> decisions; the text below (including "design only" and the status lines) is as of when it was
> written. Shipped: M1–M4 (session holder, core boundary, separate core, self-signed trust checks)
> in 0.2.0; M6 (other machines over SSH, the headless Linux core and its signed tarball) in 0.3.0,
> with Linux fixes in 0.4.1. Not built: M5 (jobs while closed), M7 (several windows), M8 (a remote
> machine's own browser), D0 (Developer ID). Current behaviour: [GUIDE.md](../GUIDE.md#how-deckhand-runs)
> (users), [DEVELOPING.md](../DEVELOPING.md#architecture) (code, the Linux core, releases),
> [PROTOCOL.md](../PROTOCOL.md) §5a (the window's link and the hub), and
> [ROADMAP.md](../ROADMAP.md) (what is next).

Issues [#4](https://github.com/McFalljb/deckhand/issues/4) (sessions keep running after the
window closes) and [#5](https://github.com/McFalljb/deckhand/issues/5) (every machine in one
sidebar). Design only: no app code has changed. Investigated at `main` 6ee5586. Modelled on
Herdr 2 (herdr-core cd12ddd, herdr-app 7fe7ac3, Apache-2.0).

Status (2026-11-08): revision 6. Both spikes are done and folded in here. M1, M2 and M3-E/F are
merged (M3-F: #44); M3-G and M3-H are in review. M1 is broken into PRs in §10.1, M2 and M3 in
§10.2, M4 in §10.3, M6 in §10.4. The user's decisions are in §2.

Revision 7 (2026-11-09): §10.4 (M6 in PRs, checked against `main` efeefb1, v0.2.0). The M6 row
in §10; §8.2's `file.read` replaced by bytes in the reply (§10.4); R10; Q12 and Q13, decided by
the user on 2026-11-09 (decision 8 in §2: the M6 release gate).

Status (2026-11-11): M1–M4 and M6 are merged: M6-A to F (#69, #70, #71, #74, #75, #81, #82) and
L1–L4 (#68, #73, #76, #77). M5 and M7 are still to do.

Note (2026-11-27, after 0.8): the window closed with "Deckhand lost its background core" while the
core ran: one failed reconnect (the core attached the new link, which ended within ~70 ms, most
likely "sent no state") gave up at once, and why went only to the app's stderr (`/dev/null`). The
window now retries with a backoff and gives up only when no core answers for 15 s or
`RECONNECTS_MAX` attempts in a minute are spent, logs to `run/window.log`, and raises its soft
open-file limit; its FSEvents stream no longer uses WatchRoot (a descriptor per path part, ~12 a
folder: EMFILE at 25 folders under launchd's 256), the roots are stat'd instead. **§5.3's per-read
peer check is kept as written**: treating EINVAL or another pid as "unknown, keep going" would
accept exactly the bytes it exists to refuse (a short-lived process holding the core's end that
wrote, then exited, gives EINVAL), and nothing else was found touching the core's end. Its
refusals now say what was seen (`peer_change_text`), so a recurrence can be told apart.

Revision 6: §10.3 (M4 in PRs, checked against `main` 2a3bd0b and the M3-G and M3-H branches).
**M4 no longer waits for D0:** the DR checks anchor on the self-signed identity (§5.4). Decisions
6 and 7 in §2; the D0 and M4 rows and the order in §10; R2, R5, Q8.

Revision 5: §10.2 (M2 and M3 in PRs, checked against `main` 5b2927d), new sizes for M2 and M3
in §10, R9 and R14–R16 in §11, rows in §12, Q9–Q11 in §13.

- **S1 (VT snapshot): GO,** via libghostty-vt's binary snapshot (GHOSTSNP v1). It was exact in
  360/360 runs. Branch `spike/vt-snapshot` 6bf748e, `tools/vt-snapshot-spike/`.
- **S2 (platform), on macOS 26.6.2 only:**
  - Audit tokens are *live*.
  - launchd detach works.
  - Holder re-exec works, but `execve("/dev/fd/N")` doesn't.
  - Ad-hoc builds can't load ad-hoc CEF under library validation.
  - Quarantine SIGKILLs a launchd-started binary.

Revision 4: §5.3 (live audit tokens), §5.5 and §7.2 (GHOSTSNP), §6 (launchd facts), §7.3 (the
keeper-gated handover replaces `/dev/fd/N`), §9, §10.1, §11, §12.

Revision 3:
- Identity is a **Developer ID designated requirement** checked by audit token, with library
  validation on everywhere. The ad-hoc mitigations are removed; §5.4 says what ad-hoc builds
  trust until the Developer ID arrives.
- Kept and added: test-only config overrides, a real successor secret, HMAC'd state files,
  mutual window ↔ core auth, and the round-2 polish (P1–P9) as implementation notes.

Contents: 1 Goal · 2 Decisions · 3 Process model · 4 What moves where · 5 Protocol and auth ·
6 Lifecycle · 7 Updates and version skew · 8 Remote · 9 Alternatives · 10 Order of work ·
11 Risks · 12 Testing · 13 Open questions · 14 Credits and licence

---

## 1. Goal and non-goals

**Goal**
- pi, Claude Code and shells keep running when the window closes, crashes or the app updates.
  Reopening reattaches to them with the screens as they are.
- Updating Deckhand, its core or its PTY holder does not stop sessions.
- A window shows sessions from cores on several machines (#5), over SSH, with no new ports or
  logins.
- One version number. The artifacts are the Mac app zip (core inside) plus a signed core tarball
  per remote target (§7.1).

**Non-goals (v1)**
- Surviving logout or reboot. Today's restore runs after those
  ([PERSISTENCE.md](../PERSISTENCE.md) "Restore").
- Several windows per core (M7).
- Browser pages or app tabs that outlive the window (decision 3).
- Agents browsing with no window open.
- Job runs that survive a core restart.
- Linux or Windows windows. A headless Linux core is in scope for #5.

---

## 2. Decisions

**By the user (2026-11-07):**

| # | Question | Decision |
|---|---|---|
| 1 | Closing the last window | The core keeps running while any session process or job run is alive, and exits after a quiet period (default 10 min) once nothing runs and no window is attached. |
| 2 | ⌘Q | Closes the window only, and sessions keep running. **Quit Deckhand and Stop All Sessions…** stops everything (class `app_quit`). |
| 3 | App tabs | May die with the window in v1. |
| 4 | Remote core updates | One-click offer when connecting to an older remote core (§8.5). |
| 5 | Apple Developer ID | **Deckhand will get one, though not now.** The design assumes it. Ad-hoc builds get no special safeguards; §5.4 states what they trust. **2026-11-08: M4 doesn't wait for it,** and nothing is built that waits for it. The checks anchor on the self-signed identity "Deckhand Self-Signed" (§5.4). The swap later is the one line `SIGN_IDENTITY_DEFAULT` in `scripts/sign.sh`. |
| 6 | What a core runs (2026-11-08) | **Every core is fully featured:** sessions, jobs, scheduler and Atlas. The window is a view of its own machine and every connected one. Remotes over SSH (M6). The local Atlas is the hub (§8.6). |
| 7 | Releases (2026-11-08) | **No release until the split is complete** (M4 merged). Then the user makes the release and sets the new core and window up on their machine. The release checklist is in §10.3. |
| 8 | Remote (2026-11-09) | **No release carries M6 until M6-A to F and L1–L4 are merged**, the Linux holder (L3) included. A remote Mac's own window and the hub: the newest connection wins, with **Take back**. Screenshots come back as bytes in the reply, with no `file.read` (§8.2, §10.4). |

**In this design (open to review):**

| Topic | Decision | Where |
|---|---|---|
| Processes | Window, core and PTY holder (herdr), not exec-in-place of the core | §3, §9 |
| Holder upgrades | The holder **re-execs itself** (its pid survives, so it stays the children's parent). Drain is only the fallback. | §7.3, §9 |
| Terminal output | Option (a): bytes plus the window's own ghostty-vt, resynced by a **GHOSTSNP** snapshot (S1). The VT formatter is only an `inexact` fallback. | §5.5 |
| Identity | A designated requirement (identifier + Team ID, Developer ID, hardened runtime), checked by audit token, **in both directions** | §5.3 |
| Sequencing | **M1 may ship ad-hoc** with a same-user residual. **The M4 window/core split (`ui` over a socket) uses the self-signed identity** (decision 5, 2026-11-08), with its residual stated. | §5.4, §10 |
| First step | M1: the holder in front of today's single-process app | §10 |
| Windows | One per core in v1; view state stays in the core | §4 |
| Lifecycle | herdr's launchd detach (unique label, fork, setsid, bootout) | §6 |
| Job runs | Stay children of the app (M1) or core (M4), not the holder | §4 |
| Editor buffers | Stay in the window. Closing a window with unsaved buffers asks first. | §4 |

---

## 3. Process model

```
 local Mac                                                     remote host (#5)
┌──────────────────────────┐
│ Window (Deckhand.app)    │  UI, CEF, app-tab frames, selection, IME,
│ ghostty-vt per shown tab │  key encoding, State replica, editor buffers
└───────────┬──────────────┘
            │ core.sock (framed), mutual designated-requirement check
┌───────────▼──────────────┐  ssh host deckhand-core connect   ┌──────────────────┐
│ Core (Deckhand Core.app) │◄──────── stdio, framed ──────────►│ remote Core      │
│ State, commands, socket, │                                   │ + its holder     │
│ jobs, ghostty-vt per     │◄── agents: pi bridges, Claude CLI, └──────────────────┘
│ terminal, persistence    │    Atlas, --ctl (NDJSON v1)
└───────────┬──────────────┘
            │ holder.sock: holder wire (grow-only; frozen bootstrap subset)
┌───────────▼──────────────┐
│ Holder (deckhand-core    │  PTY masters, every session process as its child,
│ hold; re-execs to update)│  waitpid, foreground pgid, byte offsets, 1 MiB tails,
└───┬──────────┬───────────┘  the in-memory HMAC key
   pi tab   Claude tab, shells
```

| Role | Owns | Dies → |
|---|---|---|
| **Window** | drawing, input, CEF, app-tab processes, ghostty-vt of shown terminals, editor buffers | Pages and app tabs go; reopening reattaches. |
| **Core** | State, `run_command`, socket and tokens, events, jobs, persistence, ghostty-vt per terminal (OSC 7501/133, mode 2004, DA/DSR, exit banners), remote links | The holder relaunches it through launchd (§6). Screens come from the tails, marked `inexact`. |
| **Holder** | PTYs, children, reaping, offsets, tails, the HMAC key. No parsing or policy. | Its terminals get SIGHUP and are marked `holder_lost`; today's restore follows. |

In M1 the "core" is today's single-process app. There is one holder per core. A second one
exists only while an upgrade fallback drains (§7.3).

---

## 4. What moves where

From the map's §2. C = core, W = window, H = holder.

| Subsystem (today's files) | v1 home | Change needed |
|---|---|---|
| PTYs, fork, reap (`pty.odin`, `pty_posix.odin`) | **H** | Calls become holder messages. `pty_foreground_busy` becomes `FOREGROUND`. Resize carries pixels (pty_posix.odin:147). |
| Job runs (`jobs_run.odin`) | **C** (the app in M1), **not H** | The reader thread's loop detector, cost and turn limits, `needs_you`, stall and timeout kills and `events.jsonl` cap, plus the inherited run-lock fd (jobs_run.odin:1-26, :149). Revisit after M4. |
| ghostty `Terminal` (`term.odin`) | **C** (+ a W copy for shown tabs) | Sizes come from the window. |
| Drawing, selection, links, IME, key/mouse encoding | **W** | On the window's copy. That copy's `Write_Pty` is dropped. |
| State (`state.odin`) | **C**, with a W replica | View state stays in C (one window). Pixel fields are W-only. |
| `run_command`, inbox, command table | **C** | `app.redraw` (commands.odin:686 and 5 others) becomes a "state changed" hook. Toasts become an event. |
| Pane room and ratio checks (panes_commands.odin 141-194) | C, given W's size | The window sends its centre size. |
| Socket, tokens, events | **C** | A stable `core.sock` from M1. Framed mode for windows. `dh_frames_*` (socket.odin:856-861) asks the window. |
| pi/Claude logic, waits, held prompts, hot reload | **C** | A core loop, not `frame()`. |
| Jobs scheduler, Atlas, bell | **C** | OS banners from `Deckhand Core.app` when no window is active. |
| Persistence | **C** | `tokens.json` and `handover.json`, both HMAC'd (§5.3). |
| Login env | **C** | Computed per spawn and sent in `SPAWN`. |
| Instance lock (`instance.odin`) | **C + H** | `instance.lock` is held `LOCK_SH` by holders and the core. `core.lock` (`LOCK_EX`) keeps one core (§7.6). |
| Browser tabs (CEF) | **W**, record in C | `browser_*` is routed to the window as tab host. No window: `{"ok":false,"code":"no_window",…}`. |
| App tabs | **W** (process too) | Exited (`window_closed`) after the window closes. |
| Editor buffers | **W** | Record in C. Closing with unsaved buffers asks first. |
| Platform table | split | Core: wake, run_later, activity, notify. Window, via `window.request`: clipboard, open_url, reveal, pick_folder, toast, appearance, `window_active`. |
| UI, fonts, menus, autotest UI | **W** | — |

---

## 5. Protocol and auth

### 5.1 Transport and framing

| Link | Transport | Framing |
|---|---|---|
| Agents, CLI ↔ core | `core.sock` | NDJSON v1, unchanged |
| Window ↔ core | `core.sock` | NDJSON hello with `framed:true`, then frames |
| Local core ↔ remote core | `ssh … deckhand-core connect` stdio | frames |
| Core ↔ holder | `holder-<rand8>.sock` | holder wire (§5.7) |
| Window ↔ holder (crash loop only) | `holder-<rand8>.sock` | `SUPERVISE` (§7.7, P6) |

- **Runtime dir:** `~/Library/Application Support/Deckhand/run/` (0700), replacing `$TMPDIR/pi-desk-<uid>`.
  macOS cleans `/var/folders` under long-lived processes. The dir is refused if a socket path
  would pass 104 bytes.
- **Stable `core.sock`** from M1, replacing `deckhand-<pid>.sock` (socket.odin:108), so adopted
  tabs keep `DECKHAND_SOCKET`/`DECKHAND_SOCKET`. PROTOCOL.md §1 changes.
- **Framed mode** (herdr's layout): `[channel u32 LE][kind u8][len u32 LE][payload ≤ 16 MiB]`.
  Channel 0 is JSON; channels ≥ 1 are terminal streams. Kinds: `DATA`, `SNAPSHOT`, `RESIZE`,
  `CREDIT`, `CLOSE`, `FOCUS` (1–6). Unknown kinds are ignored.
- **Frozen:** the header, the 16 MiB limit and the kind numbers (golden vectors in
  `tests/framed-wire/v1/`, code in `src/corewire/`). Kind 0 is reserved and never sent. A new
  kind may be added, but a sender never needs the peer to understand it unless the peer listed
  it in `features` (§5.2): an old peer drops it silently.

### 5.2 Handshake

The hello reply gains `generation` (today's `v`), `version`, `features`, `methods`, `machine`,
`holder_wire` and `snapshot` (the formats this side can decode, best first:
`["ghostsnp/1", "vt"]`). Today no socket token maps to `ui` (socket.odin:850; `.UI` is in-process only).
M4 adds the first one, which makes §5.3 the critical boundary.

### 5.3 Auth (Developer ID model)

**Identity = a designated requirement (DR)**, checked against the peer's **audit token**.

**The token is live (S2, Q1).** `LOCAL_PEERTOKEN` and `LOCAL_PEERPID` report the process that
*last did I/O* on the peer socket, re-resolved on every call, not the process that connected:
- after an exec, they report the new image (same pid, new pidversion);
- after an fd handed to a forked child, they report that child;
- after the peer exits, they fail with `EINVAL`.

So the rule is:
- **Read the token at accept, before reading any byte**, and run the DR check (steps 1–4) on it.
- **On every read**, call `getsockopt` again. Drop the connection if `pid` or `pidversion`
  differs, or on `EINVAL`.
- Deckhand's own binaries open their own connections with `SOCK_CLOEXEC` and never share the fd.
- **Residual:** bytes written by another process X that land in the same `read()` as a later
  write by the genuine G are attributed to G. This needs X to share G's fd, which hardened
  runtime (no task-port injection) and CLOEXEC rule out.
- **Today's Claude token check has the same weakness** (`socket_claude_peer_ok`,
  socket.odin:247-258). It reads `LOCAL_PEERPID` once, at hello, and gets the last writer. The
  check is same-user anyway, so this is a residual; PROTOCOL.md gets a line.

The DR check:
1. Get the peer's code with `SecCodeCopyGuestWithAttributes(kSecGuestAttributeAudit)` on the
   saved token. A token whose process exec'd since gives `errSecCSNoSuchCode` (-67065).
2. Check it with `SecCodeCheckValidity(kSecCSStrictValidate)` against the requirement:

```
anchor apple generic and certificate leaf[subject.OU] = "<TEAM_ID>"
  and identifier "dev.deckhand.app"      (window)  /  "dev.deckhand.core"  (core, holder)
```

3. Read the code flags, and require `CS_RUNTIME` (hardened runtime) and no `get-task-allow`.
   **From D0 only**: S2 showed an ad-hoc binary under hardened runtime and library validation
   refuses ad-hoc libraries ("different Team IDs"), so ad-hoc builds can't turn the runtime on with
   CEF.
4. Read the **version from the signed `Info.plist`** (`kSecCodeInfoPList`), which serves as the
   `seq` for floors (P5).

XPC's `xpc_connection_set_peer_code_signing_requirement` does the same check. Use it if a link
moves to XPC; the Unix socket stays for agents and remote.

**Library validation stays on** in the window, the M1 app and `Deckhand Core.app`. CEF and its
helpers are signed under the same Team ID. Entitlements stay as in `app.plist` today:
`allow-jit` and `allow-unsigned-executable-memory`. **Never** `disable-library-validation`,
`get-task-allow` or `allow-dyld-environment-variables`. A copy of the app with any modified
binary or library can't carry the team's signature, so it fails the DR or won't load (this closes
review round 2's B1).

| Link | Check | Anti-accident only |
|---|---|---|
| Window → core | The window's DR. Its version ≥ the core's **window floor**: the highest window version seen attached, lowered only by a `ui` request from an attached window (P5). | The window token in `run/window.token` (0600, never in any environment). The peer must not descend from a holder. |
| **Core → window (B4)** | The window checks the core's DR on `core.sock` before sending anything. A genuine window pointed at a fake core refuses it. | — |
| Core → holder | The core's DR. The holder **refuses `HELLO` while a core is attached**, and a ping timeout frees a hung one. After a crash, any core with the DR and `version ≥ floor` may connect; the floor is the highest version that stayed attached and healthy for 60 s. After a planned handover, only the successor holding the **successor secret** may connect (§7.2). | — |
| **Holder → core (P9)** | The core checks the holder's DR before any `SPAWN`, because `SPAWN` carries the environment and its tokens. It checks again after every re-exec. | — |
| `ready` socket (§6, P8) | The launcher checks the peer is its launched child (pid) **and** has the DR before sending the environment or a secret. | — |
| Agents → core | Unchanged (PROTOCOL.md §2). Claude tokens still require the peer to *descend from* its tab (socket.odin:247-258), the opposite polarity of the holder rule; both hold. **At M4, bridges switch to a challenge-response hello** (an HMAC over a nonce), so a fake core can't harvest their reconnect tokens. | — |
| Remote | §8.3 | — |

**A genuine binary under attacker config (B2).** A signed binary passes the DR whatever its
environment or arguments, so release builds must not be steerable that way:

| Knob | Release builds |
|---|---|
| `DECKHAND_SCRIPT`, scene hooks, `DECKHAND_QUIET`, update fixtures (main.odin:1154-1156) | compiled out (`-define:DECKHAND_TEST_HOOKS`) |
| `DECKHAND_RUNTIME_DIR`, `DECKHAND_DATA_DIR` overrides (main.odin:89-126, socket.odin) | compiled out; fixed paths |
| `--print-token script` and `--print-token control` (main.odin:1100) | compiled out. A control token is minted only by the user, from Settings › Copy a control token (`ui`). |

`scripts/release.sh` builds without hooks and fails if hook strings remain in the binary. Test
and dev builds keep the hooks; they never carry the release DR's identifier.

**State files are authenticated (B3).**
- The holder generates a 256-bit **HMAC key** at start and keeps it in memory only. It survives
  re-exec through the state fd and is sent in `WELCOME`, only to a DR-checked core.
- The core MACs `tokens.json` and `handover.json` (HMAC-SHA256 over the whole file).
- **A bad or missing MAC fails closed:** handover state is discarded (a crash-style restore), and
  every token in the file is treated as unknown. Bridges and Claude tabs then show "Reconnect
  needed: restart this tab", which is offered, not automatic. A read-only Claude tab with no
  trusted ack state is stopped (docs/CLAUDE-TABS.md §1a).
- If the holder is gone, its key is gone too. Its sessions are gone as well, so nothing is lost
  by the files becoming unverifiable.

`tokens.json` (0600) is rewritten atomically on every mint and revoke. It holds hashes only, never
tokens:
- pi env tokens, with a used flag;
- pi reconnect tokens;
- Claude tokens, with the tab's root pid (`claude_pids`);
- the read-only ack state and nonce.

**Residual risk (with a Developer ID):**
- Same-user code with Accessibility or other TCC grants (synthesised input).
- Root, or SIP turned off.
- A user tricked into running a modified app and approving it.
- Killing everything: SIGKILL of the holder, which is visible.
- **Data-dir tampering outside the MAC'd files:** `workspace.json`, Claude's and pi's own settings,
  `apps.json`, job notes. Today a same-user process can already set `claude_skip_permissions`
  in `workspace.json` (written at persist.odin:529, restored at :669), or edit
  `~/.claude/settings.json`.
- The re-exec TOCTOU (§11, R3).

Permissions as in herdr and today: dirs 0700 and refused if not owned or not real; sockets,
token and handover files 0600.

### 5.4 Until the Developer ID

Ad-hoc builds have no team identity, so **every check above degrades to "same user"**. S2
showed the token yields a CDHash even for ad-hoc code, so the core and holder *could* pin each
other's CDHash. Per decision 5 that isn't planned: a pin doesn't stop a same-user process running
the genuine binary, and the Developer ID replaces it. In ad-hoc builds the DR checks are skipped
(self-signed builds run them, below), with a single banner in Settings: "This copy isn't signed
with Deckhand's Developer ID: other programs running as you can control its sessions". The holder still keeps
its HMAC key and its successor secret. Those raise the bar against accidents, not against a
determined same-user process.

This is close to today's position. A same-user process can already flip
`claude_skip_permissions` (persist.odin:529/669), edit Claude's settings, or relaunch a modified
copy that restores the workspace. What ad-hoc M1 adds is that such a process can connect to the
holder and type into any terminal.

**Rule:**
- **M1 (holder, no socket `ui`) may ship ad-hoc** with that residual, stated in GUIDE.md.
- **M4 (window/core split, `ui` over a socket) uses the self-signed identity** (decision 5,
  2026-11-08). It does not wait for the Developer ID.

**The self-signed identity (M4).** Builds are signed with "Deckhand Self-Signed"
(`scripts/sign.sh`; `scripts/make-signing-identity.sh` makes it). Its designated requirement is
the identifier plus the certificate leaf hash: `identifier "dev.deckhand.core" and certificate
leaf = H"<sha1>"`. Each process builds the requirement from its own signature at start, so no hash
is committed:

| Own signature | Mode | A peer must have |
|---|---|---|
| ad hoc (`DECKHAND_SIGN_IDENTITY=-`, CI) | `Adhoc` | the same user and the expected identifier |
| "Deckhand Self-Signed" | `Self_Signed` | the expected identifier and our certificate leaf hash |
| a Developer ID (D0) | `Developer_Id` | the §5.3 requirement (anchor apple generic, our Team ID), `CS_RUNTIME` and no `get-task-allow` |

- **D0 is then one line:** `SIGN_IDENTITY_DEFAULT` in `scripts/sign.sh`. `release.sh` already
  signs a Developer ID with the hardened runtime and notarizes it, and the checks pick the mode
  from the process's own signature.
- **What self-signed stops:** other users, stale sockets, stray or wrong binaries, and code
  signed by anyone else.
- **What it doesn't stop: a same-user attacker.** `codesign` may use the key without a prompt
  (it is imported with `-T /usr/bin/codesign`), so any process of the user can sign its own code
  with it. Without the hardened runtime, `DYLD_INSERT_LIBRARIES` also loads into the genuine
  binary. This is the ad-hoc residual above, stated in GUIDE.md the same way.
- **The hardened runtime stays off until D0.** Library validation compares Team IDs, and a
  self-signed certificate has none. S2 showed ad hoc can't load CEF that way. **Checked in M4-A
  (macOS 26.6.2): no, as expected.** A small program signed with Deckhand Self-Signed and
  `--options runtime` (with and without `app.plist`'s entitlements) can't `dlopen` the CEF framework
  of a self-signed build: "mapping process and mapped file (non-platform) have different Team
  IDs". The same program without the runtime loads it.

### 5.5 Terminal streams (option a)

```
window: term.attach {tab_id, history_lines}       → {channel, offset}
core:   [ch][SNAPSHOT] meta JSON + GHOSTSNP bytes at that offset (screen first, then history)
core:   [ch][DATA] bytes from offset, coalesced ≤ 8 ms or 64 KiB
core:   [ch][RESIZE] {offset, cols, rows, xpixel, ypixel}   (applied at that byte offset)
window: [ch][DATA] encoded input · [ch][CREDIT] n · [ch][FOCUS] · term.detach
```

- The core is the only resize authority, and the only one that answers terminal queries.
- **Snapshot = meta JSON + GHOSTSNP** (libghostty-vt v1.4.0 `snapshot.h`). S1 measured it
  **exact in 360/360 runs**, including snapshots taken mid-escape and mid-UTF-8. It carries
  everything:
  - both screens and their scrollback, cursor, pen and saved cursor;
  - modes, margins, tab stops, charsets, palette, title and pwd;
  - kitty keyboard flags, hyperlinks, DECSCA protection, OSC 133 marks;
  - the unfinished parser input.

  Meta holds what Deckhand keeps beside the terminal: the `format` used, `offset`, cols/rows/
  pixels, OSC 7501 status and exit state.
- **Fallback: the VT formatter** (`ghostty_formatter_terminal_new`), marked **`inexact`**, used
  only when the two sides share no `ghostsnp/N`. S1 found it loses:
  - the primary screen while the alt screen is up (everything behind vim, htop or Claude Code);
  - the DECSC saved cursor;
  - per-cell DECSCA;
  - OSC 133 marks.
- **Versions:** GHOSTSNP v1 makes no compatibility promise, and a decoder rejects other
  versions. Both sides list `snapshot` formats in hello (§5.2). **Every libghostty bump** runs an
  old-encode/new-decode round trip before shipping; this goes on DEVELOPING.md's checklist for
  rebuilding libghostty-vt.
- **Size:** 10k lines of styled scrollback at 200×60 is 9.6 MB, 1.7 MB with zstd, against the
  50 KB screen alone. Encoding takes 2.5–4.9 ms and decoding 6–11 ms, so speed is no issue.
  Snapshots are therefore:
  - **compressed**: the codec's `OPT_COMPRESS_HISTORY` locally; zstd on streams and over remote
    links;
  - **exempt from credit**, sent on their own queue, which a newer snapshot replaces;
  - **streamed screen-first**: the window renders at the codec's `READY` marker (about 50 KB),
    and history pages follow newest→oldest.

  The codec has no "N history lines" option, so `history_lines` is enforced by the decoder
  stopping early.
- **Every terminal sets `OPT_CONTINUATION_MAX_BYTES` at creation**, in the core and in the
  window. Encoding fails with `Invalid_Value` if the parser is mid-sequence without it, and also
  while an unfinished sequence is over the limit (a 2 MiB OSC 52 against a 1 MiB limit). **Such a
  terminal can't be snapshotted until the sequence ends.** Retry after the next ground state, and
  set the limit to the largest sequence Deckhand accepts.
- **Decoded terminals keep no callbacks** (write_pty, title, bell, OSC 7501/133, colour scheme)
  and no continuation tracking unless `DECODER_OPT_RETAIN_CONTINUATION` is set. The window and a
  new core re-register them through one helper shared with `term_start`, and re-apply the theme if
  theirs differs.
- **A snapshot fits in one frame (16 MiB, §5.1).** The sender trims scrollback, oldest lines
  first, until the encoded (compressed) snapshot fits; the frame limit is never raised for it.
- Hidden tabs aren't streamed; detach 2 s after a tab is hidden.

### 5.6 Flow control

| Where | Rule |
|---|---|
| Core → window | Credit for `DATA`, starting at 256 KiB. More than 4 MiB behind: a fresh `SNAPSHOT`. Snapshots are exempt from credit and sent compressed, screen first (§5.5). Channel 0 never blocks. |
| State | Deltas at ≤ 60/s. Overflow sends a full state. |
| Holder → core, core attached | Queue 8 MiB, then stop reading the PTY (as herdr does). |
| Holder, no core for more than 3 s | Read into the 1 MiB tail only, so programs never stall. Offsets keep counting. |

### 5.7 Holder wire

Layout (herdr's): `[kind u8][terminal u32 LE][len u32 LE][payload ≤ 16 MiB]`. Control payloads are
JSON; terminal bytes are raw.

- **Frozen forever:** the header, `HELLO`, `WELCOME`, `REFUSED`, `UPGRADE` and `UPGRADE_FAILED`,
  with their required fields.
- **The rest is grow-only**, versioned by `wire`. Unknown fields are ignored; an unknown kind gets
  `UNKNOWN{kind}`.

| core → holder | holder → core |
|---|---|
| `HELLO{wire, successor_secret?}` | `WELCOME{wire, instance, pid, holder_rev, previous: none\|handover\|crash\|upgrade, hmac_key, terminals[{id, pid, pgid, cols, rows, xpixel, ypixel, offset, exit}]}` |
| `SPAWN{argv, env, cwd, cols, rows, xpixel, ypixel}` | `TAIL{start u64}` + bytes |
| `INPUT` | `OUTPUT`: `start u64` + bytes |
| `RESIZE{cols, rows, xpixel, ypixel}` | `SPAWNED{pid, pgid}` · `SPAWN_FAILED{error}` |
| `SIGNAL{signal, target: pid\|pgroup}` · `RELEASE` | `EXITED{code, signal, offset}` (after output up to `offset`) |
| `GOODBYE{mode: handover\|shutdown}` | `GOODBYE_ACK{terminals[{id, offset}], successor_secret}` |
| `FOREGROUND` | `FOREGROUND_IS{pgid}` |
| `INPUT_IF_IDLE`: `id u64` + bytes (holder_rev 8+) | `INPUT_RESULT{id, result: written\|busy\|gone}`: written only while the terminal's foreground group is the child's own, checked (`tcgetpgrp`) as the holder takes the bytes; busy and gone write nothing. A core sends it only to a holder whose `holder_rev` says it knows it, else `FOREGROUND` then `INPUT` (#141) |
| `UPGRADE{path}` | `UPGRADE_FAILED{error}` |
| `PING` (every 5 s) | `PONG`. A core that misses pongs for 30 s is dropped (counted on a clock that stops while the Mac sleeps). A dropped core that still runs attaches again, as after an `UPGRADE` (same instance and key; #108). |
| — | `REFUSED{code: wire\|identity\|floor\|attached\|secret, error}`, then close |

The holder disclaims TCC responsibility at start (herdr's `macos_responsibility.rs`).

### 5.8 State replication

- `state.subscribe` returns `state.full{version, state}`, then `state.delta{version, sections}`.
  The sections are `projects`, `sessions`, `tabs:<s>`, `panes:<s>`, `settings`, `jobs`,
  `confirmations`, `notifications`, `update`, `panels:<tab>` and `machines`.
- The window decodes into a replica with `State`'s shape (a new decoder, M3).
- Core → window messages: `toast`, `confirmation.parked`, `window.request{op}`/`window.reply`, and
  `tab_host.call` (answered by `finished`).

---

## 6. Lifecycle

**Starting a process outside the app** follows herdr's launchd model (macos_launchd.rs:176-262):
1. The launcher makes a 0700 temp dir with `job.plist` (0600) and a `ready` socket. The label is
   unique per launch: `dev.deckhand.<core|hold>.<pid>.<ns>`.
2. It runs `launchctl bootstrap gui/<uid>` and removes the plist. The plist sets
   `RunAtLoad=true`, `KeepAlive=false`, `AbandonProcessGroup=true`,
   **`ProcessType=Interactive`** and `LimitLoadToSessionType=Aqua`.
3. The job runs `deckhand-core hold --ready ready` (or `deckhand-core-serve serve --ready ready`)
   as its own process. *As first built* it ran `deckhand-core __detach <ready>`, which forked a
   `setsid` child and the launcher then booted the job out; that child belonged to no job and
   outlived a logout in the dead login (#202). Now the job stays loaded while its process runs,
   and launchd stops it when the login ends.
4. The process connects to `ready`. The launcher **checks the peer (pid + DR, P8)**, then sends
   the inherited environment and, for a handover, the successor secret. The process acks and
   serves. A failure boots the job out (which stops its process); a job whose process ended is
   swept by a later launch.

A failed bootstrap falls back to a direct spawn, with a logged warning.

S2 facts (macOS 26.6.2):

| Fact | Consequence |
|---|---|
| Bootstrap takes 7–25 ms and the handshake 33–70 ms; the environment arrives intact (74 vars) | Fine for on-demand start |
| `ProcessType` sticks through fork, exec and bootout: Background = pri 4, Standard = 20, Interactive = 31 | Set `Interactive` explicitly |
| **Bootout kills the job's own process.** Only a forked, setsid child survives. | The fork in step 3 is required |
| A launcher killed between bootstrap and bootout **leaks the job** (loaded, not running), and the waiting child dies of SIGPIPE | A stale-job sweep at every launch (herdr's `remove_stale`). Launcher and child ignore SIGPIPE and log a failed handshake. |
| A fixed label fails while loaded (`Bootstrap failed: 5: Input/output error`) | Unique labels |
| `launchctl submit` makes a **KeepAlive** job that respawns | Never use it |
| A quarantined binary is **SIGKILLed at exec**, from launchd too (`OS_REASON_EXEC`) | Strip quarantine after verifying (§7.1) |
| `responsibility_spawnattrs_setdisclaim` works | The holder and core are TCC-responsible for themselves |

| Event | What happens |
|---|---|
| A core is needed (window, `deckhand DIR`, `--ctl`) | Connect to `core.sock`; else launch as above and wait up to 15 s. |
| Core starts | Take `core.lock` (EX) and `instance.lock` (SH). Adopt the holder (`HELLO`, `WELCOME`/`TAIL`). Restore from `handover.json` if fresh and its MAC verifies, else from `workspace.json` + `tokens.json`. Serve. |
| ⌘Q, window closes | The window exits and sessions run on. A notice the first time. |
| Idle | No window, no live tab process and no job run for 10 min: save, exit. A holder with no terminals exits. |
| Quit Deckhand and Stop All Sessions… | `quit` (class `app_quit`): persist, `GOODBYE{shutdown}`, exit. |
| Core crashes (M4+) | The holder relaunches it **through the launchd launcher** (backoff as holder.rs:423-447), so the core never descends from the holder. |
| App crashes (M1) | Nothing restarts it. Sessions run on, and the next launch adopts them. |
| Logout or reboot | Everything stops; today's restore follows. As first built it was not so (#202): the core and the holder belonged to no launchd job once the launcher booted the job out, so a logout left them running in the dead login. Now each is its job's own process, which launchd stops at logout; and the next login's window replaces a core from another login, and that core the holder (audit session check, `src/core/login_session.odin`); a launch that fails with launchd's `141: Reentrancy avoided` has no direct fallback. A real logout has not been checked by hand. |

Rejected:
- **The window spawning the core** (fork + setsid). Herdr's reason, "macOS kills the app's
  coalition on quit" (0.1.17), **did not reproduce on 26.6.2**: a plain fork + setsid child
  survived an AppleScript quit, SIGTERM and SIGKILL of the app. Force Quit (⌥⌘⎋), logout and
  macOS 14/15 are still untested. The launchd path is kept because a direct child:
  - **stays in the app's coalition** (jetsam and energy accounting, and any RunningBoard
    coalition termination);
  - **is TCC-attributed to Deckhand.app** while the app lives;
  - only S2's launchd child had its own coalition and its own responsibility from the start.

  The disclaim fixes TCC attribution on its own; the coalition is the remaining reason.
- **An SMAppService login agent:** it needs a Login Items prompt; deferred to M5.

---

## 7. Updates and version skew

### 7.1 Artifacts

```
Deckhand.app/                                  self-signed until D0, then Developer ID, notarized
  Contents/MacOS/Deckhand                      window, dev.deckhand.app
  Contents/Frameworks/…CEF…                    same Team ID, library validation on
  Contents/Helpers/Deckhand Core.app/          dev.deckhand.core: deckhand-core (serve | hold |
      Contents/MacOS/{deckhand-core,deckhand}  connect | check | install | __detach), the CLI,
      Contents/Resources/integrations/…        pi and Claude integrations
```

- **App updates stay as today:** the Ed25519 `.sig` (v2 manifest) plus codesign and CDHash
  checks. Release step: **test the new zip with the current release's updater**
  (`tests/scripts/update.sh` driven by the previous release's binary) before publishing.
- **Remote targets:** `deckhand-core-<v>-<os>-<arch>.tar.gz` plus `.sig`, in today's manifest
  format (`cdhash none` on Linux). That is Ed25519, never checksum-only.
- **Install:**
  - Copy the nested Core.app from the verified bundle to
    `~/Library/Application Support/Deckhand/core/<v>/`, strip `com.apple.quarantine` **after verifying** (S2: a
    quarantined binary is SIGKILLed at exec, launchd included), and check the DR. Data files go in
    `Contents/Resources` only: S2 showed a data file in `Helpers`, `MacOS` or `Frameworks` fails
    signing and `--verify --deep --strict`; a signed Mach-O in `Helpers` is fine.
  - `current` and `previous` are symlinks switched by rename.
  - A version is collected when it is neither of those, nothing runs from it, and no tab was
    started from it. The integrations live there, so live tabs keep their paths across an app
    swap.
- **TCC:** with the Developer ID or the self-signed identity, grants follow the DR and survive
  updates. Ad-hoc builds re-prompt at every core version, and Full Disk Access silently stops
  applying (§5.4).

### 7.2 Core handover (byte-exact)

1. Old core → holder: `GOODBYE{handover}`.
2. Holder: stops `OUTPUT` and replies `GOODBYE_ACK{terminals[{id, offset}], successor_secret}`.
   The secret is a fresh 256-bit random value, valid for 60 s and for one `HELLO`. The holder
   keeps reading into the tail from there.
3. Old core:
   1. feeds bytes up to each acked offset into its emulator;
   2. snapshots each terminal **at exactly that offset**, in GHOSTSNP if the successor lists the
      same `ghostsnp/N` (from `deckhand-core check`), else in VT (`inexact`):
      - a terminal whose unfinished sequence is over the continuation limit can't be encoded
        (§5.5). It is written as VT, marked `inexact`, and the holder's tail carries on from the
        offset;
      - snapshots go to `handover/<id>.snap` (0600, codec history compression), named in
        `handover.json`;
   3. writes `handover.json` (0600, HMAC'd) with `min_reader`, runtime ids, the tab ↔ terminal
      map, pending confirmations, held Claude texts and waits, and the snapshot offsets;
   4. flushes `workspace.json` and points `current` at the successor;
   5. launches the successor, passing the secret over the peer-checked `ready` socket (§6);
   6. releases its locks.
4. New core: `HELLO{successor_secret}` (and the DR). It decodes each snapshot, then
   re-registers the callbacks and the theme (§5.5). Then `WELCOME` and `TAIL{start}` per terminal:
   - `start == snapshot offset`: exact;
   - `start < snapshot offset`: skip the overlap;
   - `start > snapshot offset`: **`inexact`**.
5. **Query replies in the replayed tail are dropped, all of them (P4).** A program that asked
   during the gap times out, which TUIs handle; a stale `^[[?1;2c` never lands in vim.
6. Requests in flight (a pending browser action, `claude_wait_idle`) are lost. Their callers see
   a reconnect. This is documented in PROTOCOL.md.
7. **How tests check exactness: a screen hash, not snapshot bytes.** That is a hash of the
   cell-by-cell dump of both screens, cursor and modes, which S1's comparator already produces.
   Re-encoding a decoded terminal gives different bytes with an identical dump (S1: 40/180
   alt-screen runs, from internal style and page order).

### 7.3 Holder upgrade (re-exec)

Only when `WELCOME.holder_rev` is older than the new core's. `holder_rev` is bumped by hand, and
CI fails if holder source changed without a bump.

S2 confirmed the mechanism on 26.6.2:
- after `execve`, the pid is unchanged, the masters are open and the children are still children
  (`waitpid` works);
- there is no SIGHUP and no output gap;
- the new image is up about 2 ms after the call.

It also showed that `execve("/dev/fd/N")` **fails on macOS** (`EACCES`: the fdesc node has no x
bit), and that a path swapped between the check and `execve` runs. A check on the *file* can
therefore never be trusted, so the terminals now pass through a **keeper-gated handover**,
checked against what actually ran.

1. The core sends `UPGRADE{path}`. The holder checks the file's DR (static code). This only
   catches mistakes early; the real check is the keeper's, in step 4.
2. **Preflight (P3):**
   - The holder serialises its state to a 0600 unlinked file:
     - terminals: id, pid, pgid, master fd, sizes, offsets, unreported exits;
     - tails and backlog;
     - **pending input queues** (P2);
     - the listener, the `instance.lock` fd and the HMAC key.
   - It runs `path hold --dry-run-resume <fd>` as a **child**, with **dup'd** masters. The child
     resumes everything except reading and writing: it parses the state, fstats the fds, and
     builds its tables. Then it prints `holder_rev` and `wire` and exits 0.
3. **Keeper and re-exec:**
   - The writer threads pause **between whole `INPUT` frames** (P2), and the pumps pause; output
     waits in the kernel PTY buffer.
   - The holder forks a **keeper**. The keeper holds the masters, the state fd, the listener and
     the HMAC key. It is the only process that has them.
   - The holder closes its own copies of all of these. It then calls
     `execve(path, hold --resume <keeper-socket>)` while holding **none of them**. Only the pid,
     and with it the children's parenthood, carries over.
   - If `execve` fails, the keeper hands everything back to the old image (same pid, same
     pidversion), which resumes and sends `UPGRADE_FAILED`.
4. **The keeper gates the handover:**
   1. The new image connects to the keeper.
   2. The keeper reads the peer's **live audit token** and requires the holder's pid with a **new
      pidversion**.
   3. It checks the DR on that token. The token reflects what the kernel actually ran: a swapped
      file fails here.
   4. Only then does it send the masters, state fd, listener and key over `SCM_RIGHTS`. S2 showed
      this costs one socket round trip in the gap.
   5. A swapped image gets the pid, and so parenthood, but **never the terminals or the key**.
      The keeper adopts them itself (step 6), and the core reports "the session holder failed
      verification".
   6. Under ad hoc (§5.4) the keeper's check is identifier-only, so it guards against accidents,
      not attackers.
5. **The new image** (after it receives the fds):
   1. **resets every signal disposition and the signal mask (P1)**. S2: an inherited `SIG_IGN`
      and blocked mask **leak into every child spawned later** (a shell whose SIGPIPE is ignored
      at entry can't trap it), and exec clears `SA_NOCLDWAIT`;
   2. sets CLOEXEC again;
   3. reaps exits from the gap (`waitpid(-1, WNOHANG)`);
   4. replays the pending input;
   5. resumes the pumps;
   6. binds a fresh socket;
   7. tells the keeper to exit.

   The core reconnects, re-checks the holder's DR (P9), and sees `previous: upgrade`.
6. **Keeper fallback, if the new image dies, fails the check, or doesn't connect within 10 s:** the masters are still
   open in the keeper, so there is no SIGHUP (S2: sessions got ppid 1 with no gap). The keeper
   re-execs the *old* holder binary in **adopt-orphans mode**:
   - It serves the same terminals.
   - The children are now launchd's, so it watches them with `kqueue EVFILT_PROC
     NOTE_EXIT|NOTE_EXITSTATUS`. **That returns the wait status for non-children** (S2 saw
     SIGTERM; M1 checks `exit(n)` too).
   - The core marks those tabs **`degraded`**: they're not the holder's children (no `waitpid`,
     no parent-based job control), but they keep output, input and exit codes, and work until
     closed.
7. **Fallback drain:** after a failed preflight, the old holder keeps its terminals, the core
   speaks its older wire, and new terminals go to a new holder.

### 7.4 App update, step by step

1. **Download and verify** as today.
2. **Confirm:** "Browser pages will reload and app tabs will restart". Sessions are no longer
   mentioned.
3. **Swap the bundle** as today.
   - **M1:** the old app performs §7.2 and quits, then `open` relaunches it. The new app, as the
     successor, gets the secret through a `ready`-style socket the relaunch helper holds. (Its DR
     is checked from M4; ad-hoc M1 checks only that it is the same user, §5.4.)
   - **M4+:** the window relaunches, runs the bundled `deckhand-core install`, and sends
     `core.handover{to}`. The core performs §7.2, then §7.3 if `holder_rev` changed.
4. **Reconnect:** windows and agents reconnect, checked against `tokens.json` (whose MAC must
   verify).
5. **Health:** a core is healthy after 60 s attached without a crash. Only then does the holder's
   floor rise to its version.

### 7.5 Version skew

| Seen at hello | Result |
|---|---|
| Same generation, core ≥ `CORE_MIN` | Works. Optional behaviour is gated on `features`. A local core older than the app is handed over at once. |
| Same generation, core < `CORE_MIN` | Locally: automatic handover to the bundled core. If that fails: **"Deckhand's background core is out of date"** (Retry, Details). |
| Core generation > app generation | **"Update Deckhand: its background core is newer than this app"**, with Update or Use this app's core (a named handover, §7.7). |
| Core generation < app generation | Locally: hand over to the bundled core. |
| Window version < the core's window floor | **"This Deckhand is older than the one last used with these sessions"**, with Open the newer version or Use this version (asked in the newer window) (P5). |
| Holder wire older than the core's | Speak the older wire (grow-only), then `UPGRADE`. |

**Grow-only API:** `schema/released-v1.json` is generated from `command_table.odin` and the
encoders: commands and args (required or optional), result, event and state fields, frame kinds,
features. A unit test (< 1 s) fails on any non-additive change. `scripts/release.sh` refreshes it
at the tag. The holder wire has its own `released-holder.json`, plus golden vectors for the frozen
subset.

### 7.6 Locks and downgrades

- Holders and the core hold `instance.lock` **SH**. A **pre-M1 app** wants it EX, so it refuses to
  start ("Deckhand is already running"), and never resumes conversations still running in holders.
- `core.lock` (EX) is the one-core rule.
- `handover.json` carries `min_reader`. An older reader fails closed and does a crash-style
  restore.
- **An older M1+ app** falls below the floor. The holder refuses it unless the running newer core
  names it in a handover (Use this app's core).

### 7.7 Failure modes and rollback

**Going back to the previous core is the user's choice (Use previous core), never automatic**
(M4-E as built, below).

| Failure | What happens | Sessions |
|---|---|---|
| A new core fails `check` | No handover; "Couldn't finish updating the background core". | Kept |
| A new core crashes | The holder's supervisor relaunches `current` with a backoff and gives up after 6 failures in a row; no automatic rollback. | Kept, `inexact` |
| A crash loop, seen by the window (P6) | The window connects to the holder directly with `SUPERVISE{status}` / `SUPERVISE{use: previous}` (window DR checked) and shows **Use previous core**. It doesn't wait for a core that never comes up. | Kept |
| Use previous core, normal case (Settings › About) | A named handover to `previous` through the running core | Kept |
| `current` swapped by same-user code | Every launch checks the DR: refused, "the background core failed verification" (a denial of service). The user can pick Use previous core. | Kept |
| Old core crashes before `GOODBYE` | A crash restart: tails, `inexact`, no query replies | Kept |
| `handover.json` missing, written for another holder run (its instance id: also another boot), bad MAC or `min_reader` too high | Fail closed: restore from `workspace.json` + `tokens.json` (whose MAC must also verify, §5.3). Parked confirmations and held texts are dropped. | Kept |
| Holder upgrade preflight or `execve` fails | Fallback drain | Kept |
| The new holder image crashes, fails the keeper's check, or doesn't connect within 10 s | The keeper adopts the orphans (§7.3 step 6) | Kept, `degraded` (exit codes kept) |
| The new holder image crashes after the keeper has exited, or a holder crashes | `holder_lost`: pi and Claude resume from disk, shells restart fresh | Lost |
| Disk full while writing the handover | Abort before `GOODBYE` | Kept |

---

## 8. Remote (#5)

### 8.1 Connection

- Only the local core dials: `ssh -S <run>/ssh-<host>.ctl -o ControlMaster=auto
  -o ControlPersist=600 host …/core/current/deckhand-core connect`, using the user's `ssh` and
  `~/.ssh/config`. Banners are skipped; prompts mark the machine `needs_login`.
- Ids are `{machine, id}`, and the sidebar groups by machine. Reconnect uses backoff; an offline
  machine is shown greyed out with its last-known sessions.
- `machine add`, `machine update` and `--via` are **`ui`-only**.

### 8.2 What stays local

| Kind | Remote session |
|---|---|
| pi, Claude, shells, jobs | On the remote host |
| Browser tabs | **On the remote's own machine only**, in a Deckhand window there; none on a headless core. Never in the local CEF: its agents' browser commands answer `browser_not_here` while it is viewed from another machine or has no window of its own (decided 2026-11-09, superseding "in the local CEF, capped"; M6-D) |
| App tabs | Left out in v1 |
| Screenshots, crops | Of its own pages, on its own machine (no bytes cross the link for them; the 2026-11-09 "bytes in the `finished` reply" plan is superseded with the CEF part) |

### 8.3 Trust in both directions

| Direction | Rule |
|---|---|
| Local → remote | SSH is the auth. The remote relay gets `ui` if it is that core's own binary and doesn't descend from a remote holder (anti-accident). **On Linux, remote `ui` = the same remote user**: there are no code-signing checks there. Requests carry `on_behalf:{kind}`. The local core checks `caller_may` first, and the remote core applies the kind's rules again (it can only lower `ui`). |
| **Remote → local** | A remote core (perhaps a compromised host) is capped at **`panel` scope for its own machine's sessions**: no `window.request` (clipboard, open_url, notify, reveal, pick_folder); OSC 52 from remote terminals is ignored; it can't confirm anything. **It drives no browser here:** its `tab_host.call` and `tab_host.event` are dropped like its `window.request`, and its core never sends them (its tabs stay on its own machine, §8.2). *Superseded 2026-11-09 (P7):* remote browser tabs in the local CEF behind a resource-request handler; dropped because this Mac's own addresses, WebSockets, WebRTC and preconnect slipped past it and a filtering proxy was too much for v1. |
| Hub door (M6-A review) | A hub gets `ui`, so the door is **closed by default** (Settings › Machines › *Allow other machines to connect to this one*, separate from Machines over SSH) and the peer must have **come in through ssh** (a root-owned `sshd`/`sshd-session` ancestor). Residual: a same-user process that can ssh to this machine (Remote Login on, keys present) while the setting is on can be a hub. Same-user code is the user's trust boundary. |
| ControlMaster | Residual: while `ControlPersist` lasts, local same-user processes (local agents too) can use the control socket. They can already use the user's SSH keys and agent. The socket is in the 0700 runtime dir. |

### 8.4 Install

`machine add` runs `uname -sm`.
- **OS and arch match:** copy `core/current`, **after re-checking its DR**.
- **Otherwise:** download the same version's tarball, verify the `.sig` locally, and copy it over
  SSH.
- It installs to `~/.local/share/deckhand/core/<v>/`, then runs harness setup (HARNESSES.md).
- **Linux:** systemd user services need **`loginctl enable-linger`** (setup asks, and shows the
  command if polkit refuses). `XDG_RUNTIME_DIR` is removed at logout, so remote sockets live in
  `~/.local/state/deckhand/run/` (0700). A headless Linux core build and release target is its own
  work item.

### 8.5 Remote updates (decided: one-click offer)

An older remote core of the same generation shows an **Update** button on its machine row. A click
copies the build as in §8.4 and runs §7.2 and §7.3 there, so its sessions keep running.
`needs_update` (below `CORE_MIN` or an older generation) offers the same button. There are no
downgrades. A core not in Deckhand's folder gets the command shown instead and is left alone.

**Why not herdr's manual update:** Deckhand owns its install folder and both ends of the wire, so
an update is a session-keeping handover. Lag is safe under grow-only but invisible. One click (not
automatic) lets the user pick the moment, because the remote sessions pause briefly.

### 8.6 Every core is a full Deckhand (decided, 2026-11-08)

- **Each core is fully featured.** Every machine's core runs its own sessions, jobs, scheduler
  and Atlas, whether or not a window is attached. A remote job runs on its own machine on schedule
  while the laptop is asleep or disconnected (on Linux, with linger; §8.4). With Deckhand closed,
  jobs need M5's login agent.
- **The window is a view.** It shows its own machine and every connected machine, grouped by
  machine (§8.1). It runs no sessions or jobs of its own.
- **The local Atlas is the hub.** It can read and act on the sessions and jobs of every connected
  machine, through the local core with its own caller kind (`on_behalf`, §8.3). Each remote core
  applies that kind's rules again.
- **Remote Atlases stay on their machine.** Each one handles its own machine and never reaches
  back: a remote core is capped at `panel` scope for its own sessions (§8.3).
- **No live Atlas-to-Atlas channel.** The hub learns what happened elsewhere from each machine's
  job results, run records and Atlas notes when it connects. A remote job that needs the user
  shows up as state on that machine. The **local core** turns it into a notification, because
  remote cores can't use `window.request`.
- **Transport:** SSH first (§8.1). The core-to-core wire is plain frames with nothing specific
  to SSH, so a direct transport (for example TCP over a Tailscale tailnet, using its identity) can
  be added later without changing the protocol. Roaming (Wi-Fi changes, sleep) is handled by
  reconnecting and resuming from byte offsets, not by UDP.

---

## 9. Alternatives

**Core restart: holder vs exec-in-place of the core** (map §6)

| | Holder (chosen) | Core exec-in-place |
|---|---|---|
| Core crash | Relaunched; sessions kept | **All sessions die** |
| Bad new core | Rollback to last healthy | All die |
| Processes | +1 | 0 |

**Holder upgrade: re-exec (chosen) vs drain (herdr)**

| | Re-exec | Drain |
|---|---|---|
| Old sessions get holder fixes | at once | only when those tabs close (weeks for a pi session) |
| Frozen wire | the bootstrap subset; the rest grows | **the whole wire, forever**. Round 1 found it too narrow before it shipped. |
| Holders alive | one | one per build still holding tabs |
| A bad or swapped holder build | preflight dry run; the keeper gates the fds on the live audit token and adopts orphans if the new image fails | hurts only new terminals |
| Code | state, fd and signal handling, preflight, keeper (~600 lines, in the holder) | none extra, but the core must speak every old wire |

Re-exec wins: a frozen full wire costs something on every future change, and with the dry run plus
the keeper, a bad or swapped holder build that fails to start never gets the terminals. Drain remains the
fallback. Also rejected: fd passing to a new process (children reparent to launchd; `NOTE_EXITSTATUS` keeps their exit codes, S2, but there's no `waitpid` or parent job control, and a core crash still needs a holder), one holder per terminal (100+ processes),
and tmux (ROADMAP 2026-10-30).

---

## 10. Order of work

Every step ships on its own.

| # | Step | Ships | Size |
|---|---|---|---|
| Q0 | ✅ **PTY master fds CLOEXEC** (merged, #18) | Closing a tab reliably hangs it up | done |
| S1 | ✅ **VT snapshot spike: GO** via GHOSTSNP (exact in 360/360; the formatter is the fallback). Branch `spike/vt-snapshot` 6bf748e. | §5.5, §7.2 | done |
| S2 | ✅ **Platform spike** on macOS 26.6.2: live audit tokens, launchd detach, re-exec and keeper confirmed; `/dev/fd/N` exec fails; ad-hoc runtime can't load CEF; quarantine kills. **Still owed:** macOS 14/15, Force Quit (manual, before M1 ships). Logout was found in use (#202): detached processes survive it, so the next login replaces them. | §5.3, §6, §7.3 | done (14/15 owed) |
| M1 | **Holder in front of today's single-process app**, ad hoc allowed (§5.4). It covers: the holder (Odin, no ghostty or sokol); its wire and golden vectors; re-exec with dry run and keeper; the successor secret; the HMAC key; MAC'd `tokens.json`/`handover.json`; launchd detach; stable `core.sock` and the runtime dir move; offsets and exact handover on quit and update; the `instance.lock` SH rule; release hooks and env overrides compiled out; the updater test against the current release. **Broken into four PRs in §10.1.** **Doc changes:** PROTOCOL.md §1, CLAUDE-TABS.md §4a (an updated plugin reaches kept Claude tabs only after a restart, which the bar offers), PERSISTENCE.md, DEVELOPING.md "Releases", GUIDE.md. | **Quitting, crashing or updating Deckhand no longer stops pi, Claude or shells**, and the screens come back. **While the app is closed:** no status or bell; the `deckhand` CLI and Claude hooks fail (a `/clear` id goes unrecorded, so restore may resume the old conversation); held prompts wait; Atlas jobs don't run; **job runs stop when the app exits** (as today); in-flight requests are lost. | 7–9 weeks |
| D0 | **Developer ID** (the user's timing): certificate; `SIGN_IDENTITY_DEFAULT` set to it (one line, `scripts/sign.sh`); `release.sh`'s existing Developer ID and notarization path; CEF signed under the team; hardened runtime and library validation on. The DR checks are already in place from M4 and switch mode by themselves (§5.4). **No longer gates M4** (decision 5, 2026-11-08). | Attacker-grade checks instead of anti-accident ones | ~1 week |
| M2 | **Boundary** (map M0): `src/core` with no sokol or Clay; the leaks fixed; a core loop. **Three PRs in §10.2.** | Compiler-checked split; hidden windows stop stalling parsing | 2.5–3.5 weeks |
| M3 | **In-process client and server** (map M1): replica and decoder, in-memory streams, the `ui` path, tab host routing. **Four PRs in §10.2.** | The real protocol under every test | 5–7 weeks |
| M4 | **Separate core** (`Deckhand Core.app`), **signed with the self-signed identity; it does not wait for D0** (§5.4). It covers: mutual window ↔ core DR checks and the window floor; challenge-response bridge hellos; lifecycle; ⌘Q and stop-all; `no_window`; the skew handshake and `CORE_MIN`; install and core handover; supervisor rollback and `SUPERVISE`. Job runs become core children; a handover waits ≤ 2 min for them, then stops them as `stopped_by_update`. Plus M3's carry-overs (M3-F2). `released-v1.json` is done (M3-E). **Six PRs in §10.3.** Two security review rounds. | **#4 done:** status, bell, CLI, hooks, held prompts and jobs work with the window closed | 6–7.5 weeks elapsed (8.5–10.5 of work) |
| M5 | Login agent; jobs while closed | Scheduled jobs with Deckhand closed | 1–2 weeks |
| M6 | ✅ (merged: the PRs are in the status line at the top) **Remote:** the SSH link and hub door, every machine in the sidebar, remote terminals, no remote browser here (each machine's agents use its own), install and one-click update, the hub Atlas; then a **headless Linux core, systemd, its holder and release target**. **Six Mac→Mac PRs and four Linux PRs in §10.4;** no release carries M6 until all ten are merged. | **#5 done** | 9.5–12 weeks Mac→Mac + 5–6.5 for Linux (§10.4) |
| M7 | Several windows | More windows | 2–4 weeks |

Order: M1 → M2 → M3 → M4 → M5, M6, M7. D0 happens whenever the user gets the Developer ID; it
gates nothing (decision 5, 2026-11-08). No release until M4 is merged (decision 7).

Remaining: about 33–48 weeks, now that Q0, S1 and S2 are done. M1 grew by 2 weeks, for the
snapshot bindings and the keeper gate. M2 grew by half a week (types and handlers that live in
window files, §10.2) and M3 by a week (the tab host's page events and the window's own replies).

### 10.1 M1 in four PRs

The split-panes lesson: fewer, larger PRs, and one combined review where that's safe. Each PR
merges on its own, keeps `main` releasable, and runs its tests in under 3 minutes.

- **The holder path stays off by default** behind the setting `keep_sessions` until PR D turns
  it on. It appears under Settings › Experimental: *Keep sessions running when Deckhand quits*.
  Like every setting, it is user-only.
- **Ad hoc throughout** (§5.4). DR checks run as same-user until D0.

| PR | Contents | Files (main ones) | Tests (time) | Review | What the user can try |
|---|---|---|---|---|---|
| **A. Snapshot and holder wire libraries** (no behaviour change) | GHOSTSNP, continuation, terminal formatter and data-enum bindings, ported from `tools/vt-snapshot-spike/ffi.odin` (6bf748e). Every terminal sets `OPT_CONTINUATION_MAX_BYTES` at creation. One callback-and-theme registration helper, used by `term_start` and by decoded terminals. `snapshot_encode`/`decode` (meta JSON + GHOSTSNP, VT fallback, screen hash). The holder wire codec as its own package, with golden vectors and `released-holder.json`. | `src/ghostty/ghostty.odin`, `tests/abi_sizes.c`, `tests/ghostty_test.odin`, `src/term.odin`, new `src/snapshot.odin` (+ `_test`), new `src/holderwire/` (+ tests), `tests/holder-wire/v1/*.bin`, `tests/vt-corpus/`, `schema/released-holder.json`, DEVELOPING.md (libghostty bump checklist) | ABI sizes; snapshot round trip and determinism by screen hash; continuation-limit failure and retry; wire golden vectors, fuzz pass and grow-only diff. All in `./build.sh test` (+~10 s). | One round | Nothing visible. Terminals behave as before (a regression check on the continuation limit: big OSC 52 pastes, kitty images). |
| **B. Holder, launch and adopt** (behind `keep_sessions`) | `deckhand-core hold`: spawn, pump, reap, tails, offsets, `FOREGROUND`, ping, refusal while a core is attached, the HMAC key, the TCC disclaim. The launchd detach (`ProcessType=Interactive`, stale sweep, SIGPIPE, peer-checked `ready`). Install to `core/<v>/`, stripping quarantine after verifying. **Unconditional:** the stable `core.sock` and the runtime dir move to Application Support (PROTOCOL.md §1). With the setting on, PTYs go through the holder. On quit: `GOODBYE{handover}`, snapshots and MAC'd `handover.json`. On launch: adopt, or crash-restore from the tails. Also MAC'd `tokens.json` written on every mint and revoke, the read-only ack failing closed, the `instance.lock` SH rule, and the pre-M1 refusal message. | new `src/holder/`, new `src/launchd_darwin.odin`, `src/pty.odin`/`pty_posix.odin` (a holder-backed `Pty`), `src/socket.odin`/`socket_posix.odin`, `src/instance.odin`, `src/persist.odin`, `src/claude.odin` (`claude_pids`, ack state), `src/main.odin`, `build.sh`, `scripts/bundle-app.sh` (`Contents/Helpers/deckhand-core`), new `tests/scripts/keep-sessions.sh`, PROTOCOL.md, PERSISTENCE.md | Holder unit tests over a socketpair (~3 s); MAC tamper tests (<1 s); downgrade lock (<1 s). Scene `keep-sessions.sh` (~40 s): 6 fake terminals, quit, relaunch, screen hash equal; kill -9 the app, then `inexact`; kill -9 the holder, then `holder_lost`; pi reconnect and Claude ancestry. Test mode spawns the holder directly and never bootstraps launchd. S2's programs re-run on macOS 14/15 by hand. | **Two security rounds** | Turn the setting on, start a pi turn and a `top` in a shell, then ⌘Q. Reopen: both are still running, with their screens. |
| **C. Holder re-exec and keeper** | `UPGRADE`, the dry-run preflight on dup'd masters, the keeper-gated fd handover (live audit token), signal and mask reset, adopt-orphans with `NOTE_EXITSTATUS`, fallback drain, `holder_rev` and its CI check. | `src/holder/upgrade.odin`, `src/holder/keeper.odin`, `src/holder/state.odin` (+ tests), `scripts/check-holder-rev.sh`, `ci.yml` | Re-exec under load (~15 s, a unit test running real processes): 5 upgrades, no gaps, no split input, swapped binary refused, killed image adopted with exit codes | **Combined with D:** one two-round security review of C+D | Dev builds only: the palette's *Restart session holder* runs an upgrade to the same build; sessions don't notice. |
| **D. Updates keep sessions; release hardening** (turns `keep_sessions` on) | The updater does a §7.2 handover before relaunch, with the successor secret passed through the relaunch helper's `ready` socket. The update prompt is reworded. Release builds compile out the test hooks, the env overrides and `--print-token` (with Settings › Copy a control token added). `release.sh` checks for hook strings. The new zip is installed by **the current release's updater**. The default flips to on. Docs: CLAUDE-TABS.md §4a, GUIDE.md (ad-hoc residual, Full Disk Access after updates), DEVELOPING.md "Releases". | `src/update.odin`, `src/update_core.odin`, `src/main.odin`, `build.sh`, `scripts/release.sh`, `tests/scripts/update.sh`, `tests/scripts/release-checks.sh`, docs | `update.sh` extended (~60 s): update from `file://` fixtures with 3 live fake sessions, then screen hashes equal and pids unchanged. `release-checks.sh` (<10 s). The previous-release updater test is release-only (~1 min). | (with C) | Update Deckhand with a pi turn running: the turn carries on through the update. |

Sizes: A 1.5 weeks, B 3–3.5, C 1.5–2, D 1–1.5, so **7–9 weeks** for M1, reviews included. Order:
A → B → C+D, with C and D on stacked branches and merged together after their combined review. M1 alone delivers most of #4's value.

### 10.2 M2 and M3 in PRs

Checked against `main` 5b2927d (split panes #11–#16, snapshots and `src/holderwire` #21). M2
starts after M1's B, C and D merge, so it plans against `main` plus those: the holder-backed
`Pty` in `pty.odin`, `core.sock` in `socket.odin`, MAC'd files in `persist.odin`,
`src/launchd_darwin.odin`, the `src/holder/` package and the compiled-out test hooks.

**What the code shows** (the map's §2, re-measured):
- Everything is still `package main` (204 files, 77k lines). The only packages are
  `ghostty`, `holderwire` and `updatesig`. `holderwire` is the model for the split: its own
  folder, its own `odin test`.
- About 74 files (43k lines) belong in the core. Of those, 23 set `app.redraw` (64 places),
  6 call `toast_show` (18), and 4 import sokol or Clay: `term.odin` (`sapp` keycodes, 38
  `font.` uses, the theme palette), `harness.odin`/`harness_install.odin` (`sapp`), `panes.odin`
  and `panes_commands.odin` (Clay ids, `app.centre`, `clay.GetElementData`), plus `dead_tab.odin`
  and `settings_files.odin` (Clay views in the same file). `socket.odin` and `comments.odin`
  call `dh_frames_*`.
- **New since the map: State and the command union use types that live in window files.**
  `Browser_Tab`, `App_Tab`, `Markdown_Tab`, `Appearance`, `Theme_Id`, `Text_Size`, `Harness`
  and about 60 `Browser_*`/`App_*` command structs are declared in `browser*.odin`,
  `app_tab.odin`, `markdown_view.odin` and `theme.odin`. Their handlers (`browser_nav_apply`,
  `browser_agent_apply`, `browser_act_apply`, `browser_polish_apply`, `app_apply`,
  `markdown_apply`) are in window files too, and mix State changes with CEF and frame calls.
- 10 window files write `state.` fields directly (18 places: `ui_job_sheet`, `harness_install`,
  `browser_nav`, `browser_polish`). The window calls `run_command` in 176 places and **uses
  the result at once in 104**.
- Editor buffers stay in the window (§4), so `editor*.odin` goes with the window and only the
  `Editor_Tab` record is the core's. View state stays in the core (§4), so M3 needs no
  `Core_State`/`View_State` split; only `Pane.rect`/`frame` (pixels) become window-only.

**How the compiler enforces the boundary:**
1. `src/core` is a package. Odin forbids import cycles and `package main` can't be imported, so
   any core reference to a window symbol is a compile error.
2. `scripts/check-core-boundary.sh`, run by `./build.sh test` and `ci.yml` (< 1 s), fails if a
   file in `src/core/` or `src/holder/`:
   - imports anything but `base:*`, `core:*` (minus `core:sys/darwin/Foundation` and other
     Obj-C bindings), `../ghostty`, `../holderwire` and `../updatesig` (the holder: not
     `ghostty` either);
   - has a `foreign import` other than `system:` libraries, so no `build/dh_*.a` (the Obj-C shims);
   - uses `intrinsics.objc_*` or an `@(objc_*)` attribute.

   A test plants each forbidden import in a temporary copy and expects the script to fail.
3. `odin test src/core` builds the core and its tests with no window code, so most unit tests
   no longer link sokol, Clay or CEF.

**Decisions this section makes:**
- **Qualified names, no alias file.** Window code says `core.run_command`, `core.Tab`. One
  exception: the window declares `state: ^core.State`, set at init to `&core.state`, so the
  34k lines of UI keep writing `state.x`. M3 points it at the replica.
- **Window hooks, then messages.** M2 adds `core.window: Window_Hooks`, a proc table filled by
  `main` beside today's `platform` table: `state_changed` (was `app.redraw`), `toast`,
  `frames_info`, `tab_host_apply` (browser, app, markdown and editor commands), and the test
  hooks. M3 replaces each entry with a message; the table's shape is the message list.
- **Every terminal keeps one emulator in M2.** The core owns `Term` (ghostty terminal, PTY,
  status). A window-side `Term_View` holds render state, selection, links and encoders, and
  reads the core's terminal in process. M3's PR H gives `Term_View` its own terminal.
- The existing `Tab_Host` struct (tabhost.odin: draw, input, capture) is renamed `Tab_View` in
  M2, so "tab host" means only the §4 routing.

| PR | Contents | Files (main ones) | Tests (time) | Review | What the user can try |
|---|---|---|---|---|---|
| **M2-A. The seams, in place** (still `package main`; behaviour unchanged) | `Window_Hooks` as above; all 64 `app.redraw` and 18 `toast_show` calls in core files go through it. `term_start`/`term_resize` take cols, rows and cell pixels; the window works them out from its pane and font. `Term` and `Term_View` split. The terminal palette moves out of `theme.odin`, because the core answers colour queries. Pane room and ratio checks take a centre size the window sends (§4) and no longer call Clay. The 18 direct `state.` writes become commands. `core_tick()` is taken out of `frame()` (inbox, pump, reap, persist, titles, jobs, pending, Claude, waits, dead tab) and is still called from it, in the same order. Clay views move out of `dead_tab.odin`, `settings_files.odin`, `harness*.odin` into `ui_*` files. | `src/main.odin`, `src/term.odin` (+ new `src/term_view.odin`), `src/theme.odin`, `src/panes.odin`, `src/panes_commands.odin`, `src/commands.odin`, `src/claude*.odin`, `src/changes.odin`, `src/harness*.odin`, `src/dead_tab.odin`, `src/settings_files.odin`, `src/socket.odin`, `src/comments.odin`, `src/tabhost.odin`, `src/ui_job_sheet.odin`, `src/browser_nav.odin`, `src/browser_polish.odin`, `src/platform.odin` | `./build.sh test` (~1 min) with new unit tests: room and ratio from a given centre size; `term_resize` by cols and rows; every former direct write as a command; a hook-count test (redraw fires once per changed command, as before). `term.odin` and `socket.odin` are `@all`, so the scenes are `./build.sh scenes --all --shard i/3`, three runs of ~2.5 min. | One round | Nothing should change. Worth a look: splits and divider drags (room checks), resizing a window with a TUI open, toasts after a menu choice, a sheet's focus. |
| **M2-B. The move to `src/core`** (mechanical) | `scripts/core-move.py` moves the core files and the types from window files into `src/core/`, then runs `odin check src` and adds `core.` at each position the compiler reports as undeclared, until it builds. The command-layer tests move with their files (`src/core/*_test.odin`, package `core`); window tests stay in `src/`. Also: `check-core-boundary.sh`, `tests/unit.py` for both packages, `tests/scenes.txt` area globs and `--check-map`, `build.sh`. **A verifier**, `scripts/core-move-verify.py`, strips every added `core.` prefix and every moved block and shows the remainder is empty, apart from a short list of hand edits (`state` pointer, `@(init)` order, `@(private)` names). | `src/core/*` (~75 files moved), every window file (prefixes only), `scripts/core-move.py`, `scripts/core-move-verify.py`, `scripts/check-core-boundary.sh`, `build.sh`, `tests/unit.py`, `tests/scenes.txt`, `ci.yml`, DEVELOPING.md (layout) | `./build.sh test` (~1 min, core tests without sokol); the boundary script and its planted-import test (< 1 s); scenes `--all --shard i/3` (3 × ~2.5 min). | **No full review.** The reviewer checks the two scripts and the verifier's output, not the diff. | Nothing visible. A developer who adds `import sapp …` to a core file gets a failing `./build.sh test`. |
| **M2-C. The core loop runs when frames don't** | When no frame has run for 50 ms (hidden, minimised, App Nap), a main-queue timer calls `core_tick()`, so parsing, status dots, exits, bells and saving go on. A `core_ticking`/`in_frame` guard stops it running inside `frame()` or inside a modal loop that `frame()` started (`pick_folder`, alerts). Jobs' and Claude waits' own timers stay. While a terminal has had output in the last 2 s, the core holds `platform_activity` (Q11). | `src/core/core_loop.odin` (new), `src/main.odin`, `src/core/platform.odin`, `src/platform_darwin.odin`, new `tests/scripts/hidden-window.sh` | Unit: the guard (a nested call is skipped and run after), the 50 ms rule on a fake clock (< 1 s). Scene `hidden-window.sh` (~25 s): hide the window, a fake pi prints 20 MiB and sets status, a shell exits; while hidden, `get_state` shows the status and the exit banner and the bell fires; unhidden, the screen hash matches. `./build.sh scenes --changed` (~2.5 min: `@core`, required + smoke). | One round | Hide Deckhand (⌘H) during a long pi turn: the Dock badge and bell arrive while it is hidden, and the screen is current the moment it comes back. |
| **M3-E. Protocol libraries** (no behaviour change) | The framed codec (§5.1: channel, kind, length; golden vectors). State by section: the encoder (from `json_write.odin`'s `get_state`) and a **new decoder into a `core.State`-shaped replica**, with `state.full`/`state.delta` (§5.8). JSON round trips for every command the window sends, under the `ui` caller. The in-memory transport: a pair of byte queues with the socket's framing and limits. | new `src/corewire/wire.odin` and `src/corewire/transport_mem.odin` (+ tests; their own package, landed first: #33), `src/core/state_wire.odin`, `src/core/state_read.odin` (+ tests), `tests/framed-wire/v1/*.bin`, `schema/released-v1.json` (first cut, §7.5) | Golden vectors and a fuzz pass over the frame decoder (< 1 s). **Replica round trip:** populated states (projects, splits, panels, jobs, confirmations) encode → decode → encode, equal. **Completeness:** a test walks `State`'s type info and fails on any field neither encoded nor listed as core-only. Command round trip over the command table (< 1 s). All in `./build.sh test` (+~5 s). | One round | Nothing visible. |
| **M3-F. The window as a client for state and commands** | The window attaches through the in-memory transport and gets `state.full`, then deltas. `state` points at the replica. Window commands are encoded, sent, parsed by the core's socket code and run as `ui`; **the window waits for its own reply, and the core sends the delta before the reply** (Q9), so the 104 call sites stay as they are. **The `ui` path:** the in-memory connection is the only way to get `ui`. It is created by `core_attach_window()`, which no socket path can reach. Core → window: `toast`, `confirmation.parked`, `window.request{op}`/`window.reply` for clipboard, open_url, reveal, pick_folder, appearance and `window_active`, replacing those `Window_Hooks` and `platform` entries. In test mode, after every script step the core compares the replica with its own state, and a difference fails the scene. | `src/core/socket.odin` (an in-memory connection type), `src/core/commands.odin`, `src/core/command_table.odin` (caller rules), new `src/client.odin`, `src/main.odin`, `src/autotest.odin` (the divergence check), `src/platform_darwin.odin`, PROTOCOL.md (window messages, marked "M4: over `core.sock`") | Unit: no socket hello, token or `ctl` path yields `ui`; delta-before-reply ordering; `window.request` with no window (`no_window`) (< 1 s). `./build.sh test` (~1 min). Scenes `--all --shard i/3` (3 × ~2.5 min), with the divergence check in every scene. | **Two security rounds** (the `ui` path and caller rules) | Nothing should change. Dev builds: `DECKHAND_PROTO_LOG=1` logs the window's frames, so the protocol can be watched. |
| **M3-G. Tab host routing** | Browser, app, markdown and editor commands from agents reach the core, which sends `tab_host.call` to the window hosting the tab and answers with `finished` (the bridges' `pending`/`finished` path, socket.odin). The handlers split: **records change in the core** (`Browser_Update`, titles, URLs, app status), and **CEF and frames work in the window**. Page-driven events (popups, titles, downloads, dialogs: `on_cef_popup` today changes State inside a CEF callback) come back as `tab_host.event`s under a **`tab_host` caller**, answers and records only, never `ui` (Q10). No window: `{"ok":false,"code":"no_window"}`. A test-mode `detach_window`/`attach_window` pair runs M4's no-window cases now. | `src/browser*.odin`, `src/app_tab.odin`, `src/markdown_view.odin`, `src/editor_commands.odin`, `src/core/tabhost_route.odin` (new), `src/core/socket.odin`, `src/core/command_table.odin`, `src/frames.odin` (hello info as a window reply), PROTOCOL.md (`no_window`) | Unit: routing with a fake host; a `tab_host` caller can't confirm, change settings or open tabs in another session; `no_window` for every routed command (< 1 s). Scenes `./build.sh scenes --changed`: the six browser groups, `app-*`, `agent-show` (~2.5 min, `--cef-jobs 3`), plus new `no-window.sh` (~15 s). | **Combined with H:** one round over G+H | Pi's browser tools and app tabs work as before. Dev palette *Detach window*: pi's next browser call reports `no_window`; *Attach window* brings the pages back. |
| **M3-H. Terminal streams** (option a, §5.5) | `term.attach`/`detach`, `SNAPSHOT` (GHOSTSNP from PR A's `snapshot.odin`, screen first), `DATA` coalesced at 8 ms or 64 KiB, `RESIZE` at a byte offset, `CREDIT`, `FOCUS`, input as window `DATA`. `Term_View` gets its own ghostty terminal, with the callbacks and theme through the shared helper and `write_pty` dropped. Hidden tabs detach after 2 s. In test mode, after every script step each shown tab's screen hash must equal the core's. | `src/term_view.odin`, `src/core/term.odin`, `src/core/term_stream.odin` (new), `src/client.odin`, `src/main.odin` (resize from the pane), `src/autotest.odin` | Unit (~4 s): stream determinism, resizes and snapshots at random offsets, compared by screen hash; credit exhaustion leads to a fresh snapshot; detach and reattach. `term.odin` is `@all`: scenes `--all --shard i/3` (3 × ~2.5 min) with the screen-hash check. The CPU and frame benchmarks (`alone`) gate the double parse: within 10% of M2's. | (with G) | Switch to a tab with 10k lines of scrollback: it shows at once. `cat` a 100 MB file in one tab and type in another: no lag. Select, ⌘-click links and scroll back as before. |

Sizes: M2-A 1–1.5 weeks, B 1, C 0.5–1, so **2.5–3.5 weeks** for M2. M3-E 1–1.5, F 2–2.5, G 1,
H 1–2, so **5–7 weeks** for M3, reviews included. Order: A → B → C, then E → F → G+H, with G and
H on stacked branches merged after their combined review. M2-B is prepared while A is open: a
trial run of `core-move.py` is how A finds every leak, and the move lands right after A, before
other work touches 200 files.

**Riskiest parts:**
- **M3-F, the `ui` path and its replies.** `ui` confirms for agents and replays Claude's flags,
  so its only door must be the in-process attach. The wait-for-reply rule hides M4's latency, so
  M4 must measure it (Q9). A UI write that bypasses commands shows up as replica divergence, so
  the test-mode check carries the weight.
- **M3-G, page events as callers.** Web content drives popups, dialogs and downloads. If those
  rode the user's `ui` capability, a page could approve a parked confirmation. They get the
  `tab_host` caller.
- **M3-H, two emulators.** S1 settled snapshot fidelity, but resize ordering, the double parse's
  CPU, and selection and links on the window's copy are new. The per-step screen-hash check and
  the benchmarks are the gate.
  - **Measured (M3-H, in process; `tests/scripts/term-bench.sh`, against 5f44db9):** idle,
    `text-flood`, `frame-pause` and a hidden tab's 95 MB `cat` are within noise of M2. A shown
    tab's 95 MB `cat` is **+40% wall and +48% CPU** (both parses on the main thread). **Accepted
    for M3:** in M4 the window is its own process and its parse runs in parallel, so M4
    re-measures wall time per process. If M4 still misses the 10%, the fallback is a per-frame
    parse budget in the window (it falls behind, and the 4 MiB rule sends a snapshot instead).
  - **Scrollback depth:** once the 20 MiB scrollback is full, the two copies may keep a
    different number of the oldest rows (the limit counts page memory, and a decoded terminal
    lays its pages out differently). The per-step check compares the newest 2000 rows.
  - **Not done in M3-H** (for M4, or when needed): `history_lines` is sent but always 0 (all
    history; the decoder could stop early); no zstd on snapshots (in process nothing is
    gained); a newer snapshot does not replace one still queued (the in-memory queue is FIFO).
- **M2-C, re-entry and timing.** The timer must never run `core_tick()` inside `frame()` or a
  modal loop. Scenes that assumed ticks happen only in `frame()` may change (R9).
- **M2-B, init order.** Package-level globals and `@(init)` procs in `core` now run before
  `main`'s. The verifier lists each one by hand.
- **Holder backpressure (from M1 PR B).** The holder stops reading a PTY once 8 MiB waits for
  the core (§5.6). The holder-backed `Pty`'s reader thread must drain whether frames run or not;
  M2-C's scene checks it with 20 MiB of output.

### 10.3 M4 in PRs

Checked against `main` 2a3bd0b (M3-F, #44) and the M3-G and M3-H branches in review
(`deckhand-m3g` b9065ba, `deckhand-m3h` fd87627). M3-F2 and M4-C plan against `main` plus G and H:
`tab_host.call`/`finished`, the `tab_host` caller, `src/core/tabhost_route.odin`, terminal
streams (`src/core/term_stream.odin`) and `Term_View`'s own terminal.

**What the code shows:**
- `deckhand-core` is the holder's binary (`src/holder/main.odin`), a bare Mach-O in
  `Contents/Helpers`, installed to `core/<HOLDER_REV>-<sha12>/` (`src/core/holder_install.odin`).
  There is no `Deckhand Core.app` yet, and no `serve`.
- `src/trust` has one mode, `Adhoc` (same user; identifier only for images). The keeper uses the
  kernel's `csops_audittoken`, because Security.framework isn't safe after fork.
- The window's bundle id is still `dev.pi-desk.app` (`scripts/bundle-app.sh`); the rename's
  0.1.8 flip changes it.
- The window still reaches into the core in process: `Window_Hooks` (`src/core/window_hooks.odin`:
  `view_open`, `tab_dirty`, `frames_info`, `browser_facts`, `term_selection`, the sheets, the
  watcher and more), the window side of `platform` (clipboard, `open_url`, `reveal`,
  `pick_folder`, appearance, `window_active`), `core.find_tab` from 42 window files (M3-G), and
  `core.term_of` in 52 places (M3-H).
- `Caller_Kind`'s zero value is `Internal` (`src/core/commands.odin`).
- `keep_sessions_default_on := true` is in `src/core/commands.odin`.

**Decisions this section makes:**
- **The checks anchor on the self-signed identity** (decision 5, §5.4). The modes are picked from
  the process's own signature, so D0 is one line. Test builds skip the DR checks as ad-hoc builds
  do (§12).
- **The window's identifier list** is `dev.pi-desk.app` until the rename's flip, which adds
  `dev.deckhand.app` (the release checklist below).
- **Behind a default until the last PR** (now flipped: "The flip as built" below)**:** `separate_core_default_on := false` in
  `src/core/commands.odin`, like M1's `keep_sessions_default_on`, with Settings › Experimental:
  *Run sessions in a background core* (user-only, read at launch). Off: the window runs the core
  in process over the in-memory link, as M3 does. On: two processes. M4-E flips it once M4-D has
  merged.
- **Then the in-process attach is test-only.** It is compiled out of release builds with the
  test hooks, so the `ui` door is the socket check alone.
- **One binary:** `deckhand-core` gains `serve`, `check` and `install` beside `hold`,
  `__detach` and `relaunch` (§7.1). Only `serve` links the core package; the holder package still
  doesn't (the boundary script).
- **Every core is fully featured** (decision 6, §8.6). `Deckhand Core.app` runs sessions, jobs,
  the scheduler and Atlas with or without a window. M4 adds nothing local-only that M6 must undo.
- **Bridge hellos prove a token without sending it.** The HMAC key is the token's SHA-256, which
  is all `tokens.json` keeps, so the file holds no new kind of secret. But its hashes *are* the
  challenge keys: a same-user process that reads the file can prove any token in it. That is the
  same-user residual (§5.4).

| PR | Contents | Files (main ones) | Tests (time) | Review | What the user can try |
|---|---|---|---|---|---|
| **M3-F2. The last hooks become messages** (after G+H merge; behaviour unchanged) | `window.request{op}`/`window.reply` for clipboard (get, set, secret, clear-if, change count), `open_url`, `reveal`, `pick_folder`, appearance and `window_active`, replacing those `platform` entries. The core keeps wake, run_later, activity, notify, `core_timer`, trash and quit. `confirmation.parked`. **Every other `Window_Hooks` entry becomes a message:** `view_open`/`goto`/`drop`/`moved`; `tab_dirty` and `unsaved_files` (the window reports dirty buffers, so the core never waits on it); `frames_info`, `display` and `frames_read` (the app tab's hello asks through `tab_host.call`); `browser_facts` (the in-process pull goes); `term_selection` (a `window.request`); the sheets, the watcher and the Changes view. **The window reads only its replica and its own copies:** the 42 files using `core.find_tab` read the replica, `core.term_of` from the window becomes the `Term_View` copy, and `tab_busy` reads the core terminal's last-output time from the replica's tab. **Limits:** a much lower decode budget for window messages than for state, and a cap on window commands run per pump (the rest wait for the next). **Missed writes:** per-section triggers, so the untracked-write check is exact, not best-effort. **Callers:** `Caller_Kind` gains `.None` as its zero value, and every caller rule refuses it; `Internal` is spelled out where meant. At the end, `Window_Hooks` holds only `state_changed` and the test hooks. | `src/core/window_hooks.odin`, `src/core/platform.odin`, `src/core/window_link.odin`, `src/client.odin`, `src/main.odin`, `src/platform_darwin.odin`, `src/core/commands.odin`, `src/core/command_table.odin`, `src/core/state_wire.odin`, `src/core/state_read.odin`, `src/core/tabhost_route.odin`, `src/term_view*.odin`, the 42 window files using `core.find_tab`, PROTOCOL.md §5a | Unit (< 2 s): every `window.request` op round trip, and `no_window` with none attached (F's missing unit test); `confirmation.parked` reaches the window; a zero `Caller` is refused by every rule; an over-budget window message is refused; a burst of 10k window commands runs over several pumps; a write to each section without its trigger fails; the core runs a scripted session with every hook nil except `state_changed`. `./build.sh test` (~1 min). Scenes `--all --shard i/3` (3 × ~2.5 min), with the divergence and screen-hash checks. | One round, with a security lens on `.None` and `window.request` | Nothing should change. Copy and paste, ⌘-click a link, Reveal in Finder, pick a folder, switch the appearance: all as before. |
| **M4-A. `Deckhand Core.app` and the self-signed DR** (starts now, against `main`) | **The bundle:** `Contents/Helpers/Deckhand Core.app` (`dev.deckhand.core`, `LSUIElement`, versioned `Info.plist`) with `MacOS/deckhand-core` (today's holder binary), `MacOS/deckhand` (the CLI) and `Resources/integrations/` (pi, claude-code). It is signed inside out with `SIGN_AS`. `release.sh` sets its version, signs it and verifies `--deep --strict`; `check-release-build.sh` covers its binaries. Deckhand.app keeps `MacOS/deckhand-cli` and the `pi-desk-cli` link, because tabs started earlier run them by path. `holder_install` copies the whole Core.app to `core/<rev>-<sha12>/` and runs the holder from it. **The DR:** `src/trust` gains `Self_Signed` and `Developer_Id` beside `Adhoc` (§5.4), picked from our own signature (`SecCodeCopySelf`). A peer is checked by its audit token (`SecCodeCopyGuestWithAttributes` + `SecCodeCheckValidity(kSecCSStrictValidate)`), and its version is read from `kSecCodeInfoPList`. `Developer_Id` is table-tested only until D0. The holder's checks use it: the `ready` peer (P8) and the holder → core check (P9). The keeper stays identifier-only (fork-safe `csops`), and the core re-checks the new image (P9). **One check, written down in §5.4:** do the hardened runtime and library validation load CEF under the self-signed identity? (Expected no, as with ad hoc.) | `scripts/bundle-app.sh`, `scripts/release.sh`, `scripts/check-release-build.sh`, `build.sh`, `src/trust/trust.odin`, `src/trust/code_darwin.odin` (+ tests), `src/core/holder_install.odin`, `src/core/launchd_darwin.odin`, `src/core/holder_client.odin`, `src/holder/detach.odin`, `scripts/check-holder-rev.sh` (bump if it asks), DEVELOPING.md "Code signing", GUIDE.md (the residual) | Trust tables for the three modes (< 1 s). Real signatures, new `tests/scripts/sign-dr.sh` (~15 s; skipped when the identity isn't in the keychain): a tiny program signed with Deckhand Self-Signed passes over a socketpair; the same program ad hoc, or under another identifier, is refused; a peer that exec'd since fails (-67065). `codesign --verify --deep --strict` of the bundle in `./build.sh` (~2 s). `keep-sessions.sh` (~40 s) with the holder from the Core.app copy. | One security round now; M4-C's two rounds cover its use on the window link | `./build.sh`, then `codesign -dr - "build/Deckhand.app/Contents/Helpers/Deckhand Core.app"`: the identifier and the leaf hash. Sessions survive ⌘Q as before. |
| **M4-B. The socket link and challenge-response hellos** (starts now, against `main`) | **Transport:** `src/corewire/transport_sock.odin` carries the framed wire over a non-blocking Unix socket, with the in-memory transport's header, 16 MiB limit and kinds. Channel 0 never waits behind terminal data. Snapshots go on their own queue, exempt from credit, where a newer one replaces one still queued (M3-H's gap). A cap on bytes queued for a peer that stops reading, then close. The peer token is re-read before each read is acted on (`trust.peer_still`). **The framed hello** on `core.sock` (`framed:true`, then frames), with §5.2's reply fields: `generation`, `version`, `features`, `methods`, `machine`, `holder_wire`, `snapshot`. Only tests use it until M4-C. **Pure tables in `src/corewire/skew.odin`** (not `src/trust`, which M4-A changes beside it): `skew_check` (§7.5's rows), the window floor (P5) and `CORE_MIN`. **A capped backlog** (`cw.Backlog`, frames and bytes) for M3-H's `link_take_credits`, so frames taken off the transport can't grow past its ceiling. **Bridge hellos:** the pi bridge and the desk tools' client prove their reconnect token by an HMAC over both sides' nonces. The core proves it too, first, so a fake core learns nothing. The token never crosses the socket again. Tokens minted from this PR are challenge-only; tabs started earlier keep the plain hello until they close (a kept pi session runs the old bridge). Env tokens (single use) and Claude tokens (ancestry-checked, no reconnect token) are unchanged. | new `src/corewire/transport_sock.odin` (+ tests), `src/corewire/wire.odin`, `src/trust/trust.odin` (+ tests), `src/core/socket.odin`, `src/core/socket_posix.odin`, `src/core/persist.odin` (`tokens.json`: a token's hello kind), `integrations/pi/extensions/bridge/index.ts`, `integrations/pi/extensions/desk/index.ts`, `integrations/pi/lib/protocol.ts` (+ tests), PROTOCOL.md §2 | Socket transport over a socketpair (< 1 s): the golden vectors as bytes; partial reads and writes at every split; 16 MiB + 1 refused; a stalled reader hits the cap and is closed; a newer snapshot replaces a queued one; channel 0 gets past a full `DATA` queue. A fuzz pass over the reader (< 1 s). A forked child writing on the fd is dropped (~1 s). Hellos (< 1 s): a fake core without `tokens.json` fails the proof and gets nothing; a replayed proof is refused; a plain hello with a challenge-only token is refused, and with an older token accepted. `skew_check` and floor tables (< 1 s). pi's own tests (`integrations/pi/test`, ~5 s). Scenes `--changed` (pi reconnect, ~2.5 min). | One security round (the hellos); the transport is looked at again in M4-C | Nothing visible. pi tabs reconnect after `/reload` and after ⌘Q as before. |
| **M4-C. Two processes** (after F2, A and B; behind `separate_core_default_on`) | **`deckhand-core serve`:** the core package under a headless main (new `src/coremain/`). It has its own run loop (CFRunLoop: wake, run_later, `core_timer`) and notifications from `Deckhand Core.app`; App Nap is held while output flows (`activity`). It takes `core.lock` (EX) and `instance.lock` (SH), owns `core.sock`, adopts the holder (`holder_client` moves with the core unchanged), restores and serves. **Job runs are the core's children** (`jobs_run.odin` is core code already). Obj-C shims are allowed in `src/coremain`, never in `src/core`. **The window over `core.sock`:** `client.odin` dials with the framed hello and checks the core's DR before sending a byte (B4). The core checks the window's DR, the window floor, `run/window.token` (0600) and that the window doesn't descend from a holder. That is the `ui` door with the default on. **Launch:** with no core, the window, `deckhand DIR` and `--ctl` launch one through the launchd launcher and wait ≤ 15 s; test mode spawns it directly. **Skew:** the hello runs B's table and shows §7.5's messages; the handover actions come in E. **Latency (Q9):** the reply wait is measured over the socket and bounded at 250 ms, after which the call shows as pending. **App Nap:** a reader's first data after idle wakes the core loop at once, so output isn't held while it naps. **Stream gaps:** `history_lines` (the decoder stops early) and zstd on snapshots over the socket. **Benchmarks:** term-bench per process; a shown tab's `cat` must be within 10% of M2's wall time, or the window gets a per-frame parse budget (it falls behind, and the 4 MiB rule sends a snapshot). Until D, ⌘Q closes the window and the core runs on; Quit Deckhand and Stop All Sessions stops it. | new `src/coremain/` (main, platform, shim `.m`), `src/client.odin`, `src/main.odin`, `src/core/window_link.odin` (a socket-backed link beside the in-memory one), `src/core/socket.odin`, `src/core/core_loop.odin`, `src/core/instance.odin`, `src/core/ctl.odin`, `src/core/launchd_darwin.odin`, `src/core/term_stream.odin`, `src/term_view_stream.odin`, `src/autotest.odin` (the checks over the socket), `build.sh`, `scripts/bundle-app.sh`, `scripts/check-core-boundary.sh`, `tests/scenes.py` (a core process per scene), new `tests/scripts/two-process.sh`, `tests/scripts/term-bench.sh`, PROTOCOL.md §2 and §5a | Unit (< 1 s), with fake identities: no socket path without the window's DR and token yields `ui`; a window that descends from a holder is refused; a fake core is refused by the window before it sends a byte; the 250 ms bound against a slowed fake core. Scene `two-process.sh` (~40 s): window and core as processes, a pi turn and a shell running; kill -9 the window, relaunch, screen hashes equal; `--ctl get_state` with no window; no core, so one is launched within 15 s. All scenes with the default on, `--all --shard i/3` (3 × ~2.5 min); with it off, `--changed`. term-bench (manual, alone, ~3 min). | **Two security rounds** (the `ui` door over a socket, the mutual DR, A's code in use) | Settings › Experimental › *Run sessions in a background core*, relaunch. Kill the window in Activity Monitor during a pi turn: the turn goes on, and its banner comes from Deckhand Core. Reopen: the screen is as it is. `deckhand --ctl get_state` answers with no window. |
| **M4-D. Lifecycle** (after C; beside E) | **⌘Q and closing the window:** the window exits and sessions run on, with a notice the first time. **Quit Deckhand and Stop All Sessions…** (`app_quit`): persist, `GOODBYE{shutdown}`, the core exits. **Dock Quit and logout** (`applicationShouldTerminate:`/`terminate:`), which skip the handover today: Dock Quit is ⌘Q; at logout both sides persist and exit, and today's restore follows. **Idle:** no window, no live tab process and no job run for 10 min, then save and exit (Q2); a holder with no terminals exits. **No window:** routed commands and `window.request` answer `no_window`; notifications are banners from Deckhand Core; app tabs exit as `window_closed` (decision 3). **Reopen** reattaches: `state.full`, terminal snapshots, browser pages reload. **Hidden and minimised:** caches keyed on `app_frames_called` refresh when shown; toasts wait while hidden instead of expiring; the minimised window gets a scene and a manual check. | `src/main.odin`, `src/platform_darwin.odin` and the app delegate (`src/native/`), `src/coremain/`, `src/core/core_loop.odin` (idle), `src/core/commands.odin` (`Quit`), `src/toast.odin`, `src/app_tab.odin`, `src/autotest.odin`, new `tests/scripts/window-attach.sh`, GUIDE.md, PERSISTENCE.md, TESTING.md (the manual list) | Unit (< 1 s): the idle rule on a fake clock (a window, a tab process or a job run each keeps the core); the quit paths as a table (⌘Q, Dock Quit, logout, stop-all). Scene `window-attach.sh` (~30 s, §12's "Window attach"): close the window, output continues, `--ctl` answers, reopen and compare; a toast raised while hidden shows after. Scenes `--changed` (~2.5 min). Manual: minimised window, Dock Quit, logout. | **Combined with E:** two security rounds over D+E | ⌘Q during a pi turn, wait, reopen: the turn finished while closed, and its banner came. Quit and Stop All: `pgrep -fl deckhand-core` shows nothing. |
| **M4-E. Install, handover and the supervisor** (after C; beside D; flips the default after D merges) | **`deckhand-core install`:** Core.app goes to `core/<v>/`, verified, then quarantine stripped, then the DR checked. `current` and `previous` are switched by rename, with §7.1's collection rule. This replaces A's `core/<rev>-<sha12>/`. **`deckhand-core check`:** version, generation, `ghostsnp/N`, `holder_rev`, wire. **`core.handover{to}`:** §7.2 with a core process on each side. Job runs: the handover waits ≤ 2 min for them, then stops them as `stopped_by_update`. **App update (§7.4, M4+):** the window relaunches, runs the bundled `install` and sends `core.handover`, then `UPGRADE` if `holder_rev` changed. **Skew actions:** a local core that is older, or below `CORE_MIN`, is handed over to the bundled one at once; *Use this app's core* (a named handover) for a newer one; *Use this version* at the floor. **The supervisor (§7.7):** the holder relaunches a crashed core through the launchd launcher, with backoff. The launcher moves to its own package, `src/launchd`, which the holder may import. Two crashes in 5 min: `previous`, and the floor isn't raised. 60 s attached and healthy: the floor rises. `SUPERVISE{status}`/`{use: previous}` from the window (DR checked), with *Use previous core*. **Old follow-ups:** the keeper's DONE/GO race; complete secret wipes; the successor retry off the main thread; a permanently hung holder (its `held_away` tabs freed after the ping timeout); the timing-sensitive tests (reexec's 5 s and the keeper's 10 s waits) driven by events or a fake clock. `holder_rev` bump. **Last commit:** `separate_core_default_on` → true, and the in-process attach becomes test-only. | `src/holder/` (supervisor, `keeper.odin`, `state.odin`, `upgrade.odin`), new `src/launchd/` (from `src/core/launchd_darwin.odin`), `src/core/holder_install.odin` (→ core install), `src/core/holder_successor.odin`, `src/core/holder_adopt.odin`, `src/core/holder_client.odin`, `src/core/update.odin`, `src/core/jobs_run.odin`, `src/coremain/`, `src/client.odin` (skew dialogs, `SUPERVISE`), `scripts/check-core-boundary.sh`, `scripts/check-holder-rev.sh`, new `tests/scripts/handover.sh`, `tests/scripts/update.sh`, PERSISTENCE.md, DEVELOPING.md "Releases", GUIDE.md | Unit: install (copy, verify, then strip quarantine; `current`/`previous` by rename; collection keeps what runs) (~2 s); the supervisor (crash counts, backoff, health timer, floor) on a fake clock (< 1 s); `SUPERVISE` refused without the window's DR (< 1 s); the job wait, ≤ 2 min, on a fake clock (< 1 s). Scene `handover.sh` (~40 s, §12's "Handover" row): 6 fake terminals, 5 handovers under load, screens `exact`, no replayed query replies, pi reconnect and Claude ancestry; kill -9 the core (`inexact`, relaunched by the supervisor); kill -9 the holder; a new core that crashes twice (rollback, `SUPERVISE`); a job run across a handover. `update.sh` extended (~60 s): update with 3 live sessions and a running job, pids unchanged, **including from an M1 build**: the new window's core adopts the M1 app's holder. Reexec and keeper tests with no fixed sleeps. After the flip: scenes `--all --shard i/3` (3 × ~2.5 min). | (with D) | Build twice and relaunch: the newer core takes over and the sessions keep running. Settings › About › *Use previous core*. Kill -9 `deckhand-core serve` twice within 5 min: "Update rolled back". |

Sizes: M3-F2 1–1.5 weeks, A 1, B 1, C 2.5–3, D 1–1.5, E 2–2.5, so **8.5–10.5 weeks of work**,
reviews included. **Order:** A and B start now, against `main`; F2 starts when G+H merge. C waits
for F2, A and B. D and E run side by side after C, on separate branches, with one combined review,
and E's last commit flips the default after D merges. Elapsed: about **6–7.5 weeks**.

**M3-F2 as built** (where it differs from the row above):
- **Facts are pushed, requests are few.** What the core read from the window (`tab_dirty`,
  `unsaved_files`, `browser_facts`, `browser_page`, `app_view`, `md_view`, `frames_info`,
  `display`, `setup_state`, `dpi`, `job_sheet_open`, `window_active`) became `window.facts` and
  `window.tab_facts`, sent whenever they change (before each window command, each frame, each
  event, each answered call). So nothing synchronous goes core → window for them, and the app
  hello needs no `tab_host.call`. `window.request` is for actions; the few with a reply
  (`clipboard_secret`, `open_url`, `copy_selection`, `term_fit`, `job_sheet`, `job_sheet_saved`,
  `job_sheet_holds_quit`) get it while the request is sent in process. Over `core.sock` (M4-C)
  they need the bounded wait, or a default: no reply answers as if there were no window.
- **`pick_folder` is not a request:** only the window's own UI opens the picker, then sends the
  command, so the core never waits on a modal. `term_selection` became `copy_selection` (the
  selection never leaves the window). `frames_read` is the window's own call.
- **Terminal facts in the record:** `Tab.has_term` and `Tab.output_recent` (set by the core's
  tick, flipped only on a change), so the window's `term_of` and `tab_busy` read the replica.
- **Not done:** per-section triggers (the untracked-write check stays best-effort); the
  scripted session with every hook nil. The window's direct reads are gone (`find_tab`,
  `term_of`, the terminal checks, the hook table; `src/window_replica_test.odin` keeps them out),
  but it still calls core procedures that read the core's globals: `core.cur()` and the other
  `State` helpers read the core's `State`, not the replica, and some read runtime the replica
  does not carry (the harness run, Claude's per-tab runtime in `claude_ready` and
  `comments_can_send`, the holder's away flag in `tab_held_away`, account and title caches, the
  file and Settings models). In two processes those read the window process's own empty copies,
  unless M4-C decodes the replica into that process's `core.state` and carries the rest.

**M4-C as built** (where it differs from the row above):
- **Two binaries in Core.app.** Linking the core package and the holder's `hold` into one
  executable trips an Odin LLVM assertion at `-o:speed` (`llvm_sz == llvm_dz`, i32 vs i16), so
  the core is `MacOS/deckhand-core-serve` (`src/coremain`, the same identifier), beside the
  unchanged holder. `core_install` keys its copy on both binaries' hashes. One binary again once
  the compiler takes it.
- **A poll(2) loop, not CFRunLoop:** a self-pipe for wake (a reader's first output after the main
  thread took it all wakes it too), the window's socket, the core timer's period as the timeout.
- **`core.state` is the replica in the window process;** the helpers that read core runtime read
  `Tab.live` (the core's tick fills it) when `core.replica_process` is set.
- **Kernel buffers:** macOS gives a Unix stream socket 8 KiB each way, so `sock_open` asks for
  2 MiB (the 95 MB term-bench flood took 8–10 s to reach the window before, 0.9–1.2 s after; in
  process 1.8 s).
- **Not done:** zstd on snapshots and `history_lines`' early stop; `--ctl` and `deckhand DIR`
  launching a core (the window does); the core's own notifications (they go through the window:
  `window.request notify`); the window floor on disk; after the core's connection ends the
  window quits (no reconnect).
- **The gaps closed after M4-C** (before the default flips): the core's runtime a window shows
  goes in State's `live` section (`src/core/core_live.odin`: the update bar, the setup sheet's
  install run, worktree clean-ups, pi's config folders to watch) and in `Tab.live` (an app's
  connection, the Changes tab's busy and notice), refreshed at every flush over `core.sock`. App
  tabs: the core mints the token and carries the app's lines (`window.command app_socket`), and
  sends inspected boxes (`window.request app_boxes`). The setup sheet's Install runs in the core
  (`harness_install`, the command the sheet showed, checked against the core's). The window's
  FSEvents go to the core (`fs_changed`): hot reload and the Changes and worktree models see
  edits inside watched folders. A Changes tab's view (diff, selection) is the window's own, its
  status the core's. The first-run sheet opens from the window when the core says it is due. A
  `tab_host.call` waits 250 ms for the window's answer (as a `window.request`), so an agent's
  `new_app_tab` gets its `created_id` at once as in process; the window's own pending commands get
  their `finished`. Test mode: a script line keeps its caller (`as`), and every state read first
  waits until the core ran what the window sent (`client_barrier`); the core's half of a script
  line (`jobs_clock`, `detach_window`) goes as `script.core`.
- **Claude tabs and the keyboard:** Core.app's CLI is `MacOS/deckhand` (`claude_cli_path` finds
  it, so the hooks get `DECKHAND_CLI`). `Tab.live` also carries a Claude tab's typed flag, its
  status bar's text (the core's dismissals and update command) and its background count
  (`claude_typed`, `claude_status`, `claude_background`). A `set_focus` from the window waits
  (250 ms at most) for the core's answer before the next key is routed, so keys typed right
  after ⌘K reach the palette, as in process.

**M4-D as built** (where it differs from the row above):
- **Quit paths are one table,** `quit_route` (`src/main.odin`, unit-tested): ⌘Q, the Dock's Quit
  and closing the window close only the window with a separate core (in process: ask the core,
  then the holder's handover, as before); Stop All goes to the core; logout terminates at once (the
  core saves on launchd's SIGTERM, the in-process window in its cleanup). `-[NSApp terminate:]`
  reaches it through an `applicationShouldTerminate:` added to sokol's delegate at run time; a
  quit Apple event with a reason is logout, restart or shutdown. The first ⌘Q's notice is a
  one-time bar in the window, never a modal alert (`src/quit_notice.odin`;
  `<data>/background-core-noticed`).
- **Reconnect, not quit:** when `core.sock` closes, the window dials again, launching a core every
  second while none answers (≤ 15 s, blocking the main thread meanwhile), then drops its terminal
  copies and facts and takes a fresh `state.full`. A stopping core lets its window go last, after
  its handover and save. At most 3 reconnects a minute; then, or when no core comes, the window
  says so once and closes as ⌘Q does: unsaved buffers keep it open, and ⌘S saves them directly. A core that ends on purpose (a Quit, Stop All) or lets a
  window go for a newer one first sends `window.request quit`: that window quits instead. A core
  that exits by SIGTERM (logout, a handover's predecessor) sends nothing, so windows reconnect.
  The core now focuses the restored current tab itself at start (`persist_after_layout`), which
  M4-C left to the in-process window's first layout.
- **Idle exit** in serve's loop (`core_idle_due`, unit-tested on a fake clock). An enabled,
  scheduled job also keeps the core (unlike Q1's default), so schedules don't silently stop
  before M5's login agent. The holder's own
  10 s idle exit (no core, no terminal) already existed.
- **`--ctl`** launches a core when `DECKHAND_SOCKET` is this data dir's `core.sock`, separate mode
  is on and nothing answers. Every core launch drops what Deckhand sets for tabs (tokens, socket,
  tab ids: `core_launch_env`), so one launched from a tab carries none of it; from a tab, Claude Code's settings
  (`CLAUDE_CONFIG_DIR`…) go too. `deckhand DIR` needed nothing new: its window launches the core.
- **The window floor** is `<data>/window-floor`, read at serve's start, written when it rises.
- **Hidden and minimised:** a toast's seconds start once the window shows; `claude_accounts`'
  per-frame cache also turns over per core tick (frames stop while hidden, and a separate core
  draws none).
- **Not done:** app tabs exiting as `window_closed` (the separate window's app tabs are the M4 gaps
  work); a minimised-window scene (TESTING.md's by-hand list instead), as for Dock Quit and logout.

**M4-E as built** (where it differs from the row above):
- **No automatic rollback.** The supervisor relaunches `current` after a crash (backoff 1 s to
  30 s, giving up after 6 failures in a row; healthy after 60 s resets the count). An automatic
  rollback was built first and dropped in review. It needed a flag that clears itself, a window
  relaunch that must not undo it, a successor reservation that must not trip it, and a build
  check that could lock a user out, all for a case the user can handle with one click.
- **Use previous core is sticky:** the palette entry (a handover to `previous`) and the window's
  offer when no core comes up both write `<data>/core/use-previous` with the current key. While
  it names the current key, the window's launches, the supervisor's relaunches and the window's
  attach (no hand-back to current) all use `previous`. Making another build current
  (`core_make_current`) removes it; nothing clears it on a timer.
- **Handover only at attach** (`client_core_connect`); M4-D's reconnect never hands over, and
  after a handover the window dials without launching (the old core starts the successor with
  the holder's secret). A successor that never says SUPERVISE within 20 s counts as a crash:
  the holder drops the successor secret, then relaunches.
- **Jobs:** a due job's next due time moves on (and an `at` job is used up) only once its run
  starts or is skipped, so one queued behind the concurrency limit, or due while a handover is
  pending, is still due for the successor.
- **Not done:** the successor retry off the main thread; the window and holder floor actions;
  update.sh's M1 extension; the launcher stays `deckhand-core-serve launch` (not src/launchd).

**The flip as built** (where it differs from M4-E's last commit):
- **`separate_core_default_on := true`, and the setting stays as an opt-out.** Settings ›
  *Sessions in a background core* (no longer under Experimental) keeps the in-process path for a
  user who turns it off; `settings.separate_core` is saved only when it differs from the default,
  so reverting that one line turns it off again for everyone who never chose. The in-process
  attach is not test-only yet: that would drop the opt-out, and it is the fallback while the
  manual checks below are open.
- **Scenes:** with the flip every scene runs with a separate core unless it says otherwise;
  `tests/scenes.py --in-process` (`DECKHAND_SEPARATE_CORE=0`) runs the old path. Scenes tagged
  `inproc` (hidden-window: the window process's own core loop) run in process by default and are
  left out of `--separate-core` runs.

**Riskiest parts:**
- **M4-C, the `ui` door over a socket.** It was a proc call no socket could reach. Now it is a DR
  check plus `window.token`, and under the self-signed identity a same-user process can pass the
  DR (§5.4). Both review rounds attack the order of checks: the token read at accept, before any
  byte; the core's DR checked by the window first; a holder descendant refused.
- **M3-F2, everything the window still reads in process.** One missed hook or `core.find_tab` is
  a crash or a silent stale read once the core is another process. The gate is the
  scripted-session test with every hook nil, plus the per-section triggers.
- **M4-E, a handover with core processes on both sides,** including from an M1 build's holder,
  and job runs that must finish or stop within 2 min.
- **M4-D, quit paths.** Dock Quit, logout and Force Quit reach the window by different AppKit
  paths. Only the first two can be scripted; Force Quit and logout stay manual.
- **M4-C, the double parse in two processes.** If the 10% isn't met, the parse budget changes
  what a busy shown tab looks like (it catches up by snapshot).

**Release readiness** (decision 7: the first release of the split):
- [x] M3-G, M3-H, M3-F2 and M4-A to E merged; `separate_core_default_on` is true (the flip's PR).
- [ ] `./build.sh test` and scenes `--all` green with the default on (done locally for the flip's
  PR, and `--all --in-process` too); the nightly full run green.
- [ ] **Manual checks:** Force Quit (⌥⌘⎋) of the window and of the core, logout (done the hard way
  on 2026-11-25, #202: the core and the holder survived it and the next login attached to them;
  fixed by the other-login check), the minimised
  window, and macOS 14 and 15 (S2's programs and D's manual list).
- [ ] **`keep_sessions_default_on := true`** (`src/core/commands.odin`) is a release blocker
  until the user has done the Force Quit, logout and macOS 14/15 checks. If they fail, the line
  is reverted.
- [ ] **The rename's 0.1.7/0.1.8 sequence is planned** (DEVELOPING.md "The rename"). The latest
  release is 0.1.6, so the 0.1.7 bridge comes first. Then the rename's PR B, the 0.1.8 flip:
  `dev.deckhand.app`, the data dir move to `…/Deckhand`, v3 signatures. The plan must say which
  release carries the split. It must also say how the data dir move treats a running core and
  holder: the runtime dir, `core.sock` and `core/<v>/` live under it, and kept tabs have
  `DECKHAND_SOCKET` set. The window identifier list gains `dev.deckhand.app` with the flip.
- [ ] Signed with Deckhand Self-Signed; `release.sh` verifies the nested Core.app;
  `check-release-build.sh` passes for every binary in it.
- [ ] The previous release's updater installs the new zip (`update-from-release.sh`). 0.1.6 is
  `6ee5586`, before M1, so that one update can't keep sessions; the release notes say so.
- [ ] Q9's reply wait measured over `core.sock` and within 250 ms; term-bench within 10%, or the
  parse budget in.
- [ ] An idle core with no window uses no measurable CPU (Activity Monitor, 5 min).
- [ ] Docs: GUIDE.md (⌘Q keeps sessions, Stop All, the self-signed residual), PROTOCOL.md §2 and
  §5a (over `core.sock`, the challenge hello), PERSISTENCE.md, DEVELOPING.md "Releases".
- [ ] **On the user's machine after the release:** one `deckhand-core serve` and one holder
  (`pgrep -fl deckhand-core`); sessions survive ⌘Q and an update; Stop All ends them.

### 10.4 M6 in PRs

Checked against `main` efeefb1 (v0.2.0: M1–M4 shipped, the separate core on by default). Planning
only: no code has changed. The user's decisions are binding: every core is fully featured and the
window is a view of every machine (decision 6, §8.6); SSH first, with the user's `ssh` and
`~/.ssh/config`; the local Atlas is the hub and remote cores are capped at `panel` scope for their
own sessions (§8.3); remote updates are a one-click offer (decision 4, §8.5); simplicity first.

**What the code shows:**
- **The window's replica is `core.state` itself** (`src/client_core.odin`): the core's helpers
  (`core.cur()` and the rest) read it, and the UI reads it everywhere. There is one `State` per
  window, not one per machine. So remote sessions reach the window **through the local core's
  State**, as a mirror the local core keeps per machine, and the window keeps talking to one core.
  This is §3's picture (only the local core dials), made concrete.
- **Ids are a `u64` from one counter per core** (`State.next_id`, `src/core/state.odin`), with
  3,377 `tab_id` uses across the core and the window. Session and project ids are `u64` too. The
  agents that read them are TypeScript (the pi bridge, Atlas), whose numbers are exact only below
  2^53.
- **The framed door is the window's only, and its link is a singleton** (`src/core/window_sock.odin`,
  `src/core/window_link.odin`: "one window at a time"). The door wants the window's identifier
  (`trust.WINDOW_IDS`), `run/window.token` and a peer that doesn't descend from the holder.
  A relay from another machine is a new kind of peer at that door.
- **There is no `connect`.** Core.app has two binaries (M4-C as built: an Odin LLVM assertion keeps
  `serve` apart from the holder's `hold`), so `connect` goes in `deckhand-core-serve`, which links
  the core package and `src/corewire`. §8.1's `deckhand-core connect` means that binary until the
  two merge.
- **`src/corewire/transport_sock.odin` works on any stream fd.** A `socketpair` whose other end is
  `ssh`'s stdin and stdout carries the framed wire unchanged: no new transport.
- **The version table is ready:** `skew_check` and `CORE_MIN` (`src/corewire/skew.odin`), the hello
  reply's `machine{os, arch}`, `version` and `generation` (`src/core/socket.odin`), M4-E's
  `core_install`, `core_make_current` and `core_handover` (`src/core/holder_install.odin`,
  `core_versions.odin`, `core_handover.odin`). §8.5's update is these, run on the remote.
- **`machines` is a reserved State section** (`STATE_SECTIONS_RESERVED`, `src/core/state_wire.odin`).
  `on_behalf` doesn't exist yet; `Caller{kind, tab_id, claude}` and `caller_may` are in
  `src/core/commands.odin`.
- **Release builds compile out `DECKHAND_DATA_DIR` and `DECKHAND_RUNTIME_DIR`** (§5.3, B2). The
  "second core on one Mac" test therefore runs in development and test builds. A release build
  reaches a second core only through another macOS user (`ssh otheruser@localhost`) or another Mac.
- **The CEF client has a request handler with `on_before_browse` only** (`src/native/cef_polish.inc`).
  P7 needs a resource request handler for every request, and **CEF gives no resolved address
  before a request goes out**. (Moot since 2026-11-09: no remote page runs in the local CEF, §8.2.)
- **zstd isn't built** (M4-C, "Not done"). Over SSH, `-o Compression=yes` compresses the whole link
  instead, snapshots included, so M6 needs no zstd.
- **The ControlPath must fit in 104 bytes, plus 17 more:** `ssh` binds a temporary
  `<path>.<16 random>` first. With the runtime dir under `~/Library/Application Support/Deckhand/run/`
  (about 57 bytes), `ssh-<host>.ctl` with a long host name passes the limit. The path is
  `ssh-<n>.ctl`, where `n` is the machine's number.
- **A core started over SSH on a Mac** has no `gui/<uid>` launchd domain unless that user is logged
  in at the screen. `launchctl bootstrap` then fails, and §6's fallback (a direct, detached spawn)
  runs: such a core has no banners of its own. That is fine, because the hub raises them (§8.6).
- **Linux, measured with `odin check -target:linux_amd64`:** `src/corewire` and `src/holderwire`
  check clean. `src/core` has about 13 errors in 8 files: the `stat` mode width, `st_flags`, a
  `poll` redeclaration, and `core_launch` and `holder_pid_exe`, which exist only in darwin files.
  `src/trust` fails only in its tests. The runtime gaps are `proc_pidinfo` (a tab's cwd, a peer's
  parent), `proc_listchildpids`, `LOCAL_PEERPID`/`LOCAL_PEERTOKEN` (live audit tokens), xattrs,
  the updater, and the Obj-C shim in `src/coremain` (notifications, App Nap). **The holder is the
  real port:** all of `src/holder` (about 2,700 lines) is `#+build darwin`. Its loop and the keeper
  use kqueue (`NOTE_EXITSTATUS`), spawn uses the TCC disclaim, and detach, relaunch and the
  supervisor use launchd. `libghostty-vt` is already vendored for `x86_64-linux-gnu` and
  `aarch64-linux-gnu`, and CI already has an `ubuntu-latest` job.

**Decisions this section makes:**
- **Ids: `{machine, id}`, packed into the existing `u64`.** Machine 0 is this Mac, so every local
  id is unchanged. A remote id is `machine_no << 40 | remote_id`. Machine numbers come from the
  registry (1–8191), never reused, and a remote id must stay below 2^40. That keeps every id below
  2^53, so the TypeScript agents read it exactly. Nothing in the 3,377 `tab_id` uses changes type.
  Every mirrored session and tab also carries `machine` (its name) in `get_state`. A command is
  routed by the machine of the id it names. One naming no id runs locally, and the window always
  names ids for a remote machine.
- **The local core mirrors, the window doesn't change shape.** For each linked machine the local
  core subscribes to the remote's state (`state.subscribe` over the link) and merges the result
  into its own State: projects, open sessions, tabs and panes, with packed ids and `machine` set.
  It also fills the `machines` section (no longer reserved): `{no, name, status, version, os,
  arch, error}`. Mirrored entries are never written to `workspace.json`. `get_state`'s redaction
  applies to them as to local ones.
- **View state for remote machines stays local.** Which session is current, and focus, are the hub's
  (§4's view state, in the local State). Commands that change a remote's tabs and panes go to that
  remote, so the layout of a remote session is shared with that machine's own window, if it has one.
- **The hub is a peer at the remote's framed door:** a framed hello with `"peer":"hub"`, the remote's
  `run/window.token` (`connect` runs as that user and reads it), a peer of this user that doesn't
  descend from the remote's holder, and the **core's** identifier (`dev.deckhand.core`, the same
  Core.app) instead of the window's. On Linux the check is the same user only (§8.3). It attaches
  through the window link's machinery with `hub` set. The remote treats it as its window but not
  as its tab host (no browser here: M6-D, §8.2), and the local core drops what a window would act on (below).
- **Terminals are relayed, not parsed.** The local core forwards `term.attach`/`term.detach` and
  passes `DATA`, `SNAPSHOT`, `RESIZE`, `CREDIT` and `FOCUS` between the window's channel and the
  remote's channel. It keeps no ghostty-vt for remote terminals, because the remote core is their
  only resize and query authority (§5.5). Credit passes through end to end.
- **Each PR reconnects its own part.** The link (M6-A) retries with backoff: 1 s, doubling to 60 s,
  reset after a minute up. Coming up again means a fresh `state.full` (M6-B) and terminals
  attached again, each from a snapshot at its byte offset (M6-C). That is exact, and needs no new
  resume message. Sending only the missing bytes is a later optimisation, if a link proves slow.
- **No `file.read`.** A remote session's screenshots and crops are made in the local window. Their
  bytes return in the `finished` reply to the remote core's `tab_host.call` (base64, capped at
  8 MiB), and the remote core writes them to its own shots dir. That gives a remote core no read
  path into the local disk. **This replaces §8.2's `file.read`** (decided by the user, 2026-11-09).
- **Behind a default until the last Mac PR:** `remote_machines_default_on := false` in
  `src/core/commands.odin`, with Settings › Experimental: *Machines over SSH* (user-only), as
  `keep_sessions` and `separate_core` were. M6-F flips it.
- **`ssh` is the user's,** run as `ssh -S <run>/ssh-<n>.ctl -o ControlMaster=auto
  -o ControlPersist=600 -o BatchMode=yes -o Compression=yes <target> '<core path>' connect`.
  `<target>` is what the user typed (a `~/.ssh/config` alias or `user@host`), and Deckhand never
  edits `~/.ssh/config`. Under `BatchMode`, a password, host-key or 2FA prompt fails as
  `needs_login`. The machine row's **Log in…** then opens a local shell tab running the same
  `ssh -S … -M` in the foreground, so the prompt happens in a real terminal and the link reuses
  that master.
- **`--via CMD`** (development and test builds only, like the env overrides) runs `CMD` in place of
  `ssh … connect`. It is how the scenes reach a second core with its own data and runtime dirs and
  no `sshd` (§12's "Remote" row).

**The Mac→Mac PRs** (each testable on one Mac; behind `remote_machines_default_on` until M6-F):

| PR | Contents | Files (main ones) | Tests (time) | Review | What the user can try |
|---|---|---|---|---|---|
| **M6-A. The link: registry, `connect` and the hub door** (starts now, against `main`) | **The registry:** `<data>/machines.json` (0600) holds `{no, name, target, os, arch, core_path, via?}`. `machine_add{name, target}` and `machine_remove{no}` are `ui`-only (`who = .User`), and `--via` is in test builds only. Adding runs `ssh … uname -sm` once to fill `os`, `arch` and the core's path: `~/Library/Application Support/Deckhand/core/current/…/deckhand-core-serve` on macOS, `~/.local/share/deckhand/core/current/deckhand-core-serve` on Linux. **`deckhand-core-serve connect`:** dials this machine's `core.sock`, launching a core as `--ctl` does when none answers. It sends the framed hello with `"peer":"hub"` and `run/window.token`, then copies bytes between stdio and the socket until either side ends. **The remote door:** `window_sock.odin` accepts that hello when the token matches, the peer is this user and not a holder descendant, and its code has the core's identifier (`trust.CORE_IDS`). The link it gets has `hub` set. **The local side:** `src/core/machines.odin` spawns `ssh` (or `--via`) on a `socketpair` and runs `transport_sock` over its end. It reads the hello reply through `skew_check` and keeps a status per machine: `connecting`, `online`, `offline`, `needs_login`, `needs_update`, `not_installed`. It reconnects with backoff, and fills the `machines` section. **Caps from the first byte:** the local core drops every `window.request` and `confirmation.parked` from a hub link and never acts on them. | new `src/core/machines.odin` (+ `_test`), `src/coremain/main.odin` (`connect`), `src/core/window_sock.odin`, `src/core/window_link.odin` (`hub`), `src/core/state_wire.odin` (`machines`), `src/core/command_table.odin`, `src/core/commands.odin`, new `tests/scripts/remote-link.sh`, PROTOCOL.md §5a (the hub hello), GUIDE.md (Settings › Machines) | Unit (< 1 s): the registry's round trip and 0600; the `ssh` argv (ControlPath ≤ 86 bytes, `BatchMode`, `--via` refused in release builds); the status table (hello reply × skew × exit code 255 with "Permission denied" → `needs_login`); backoff on a fake clock; the remote door refusing a window identifier, a holder descendant and a wrong token. Scene `remote-link.sh` (~30 s): a second `serve` with its own `DECKHAND_DATA_DIR` and `DECKHAND_RUNTIME_DIR`, reached through `--via 'build/deckhand-core-serve connect'`. `machine_add`, then `online` with its version; kill -9 the remote core, then `offline`, then `online` again after it relaunches; a `window.request clipboard_set` from the remote never reaches the window. | One security round (the hub door, the dropped requests) | Settings › Experimental › *Machines over SSH*, then Settings › Machines › Add another Mac (with *Allow other machines to connect to this one* on there; `localhost` is refused: a core can't be its own hub). The row shows its version and a green dot, and turns grey when that machine sleeps. |
| **M6-B. Every machine in the sidebar** (after A) | The local core sends `state.subscribe` on each link and keeps the remote's `state.full`/`state.delta` as a per-machine mirror. It merges that into State with packed ids and `machine` set: projects, open sessions, tabs and panes (`sessions`, `tabs:<s>` and `panes:<s>` sections under packed ids). Its own deltas go to the window. Coming up again replaces the mirror from a fresh `state.full`. **The sidebar groups by machine:** this Mac first, then each machine under its name with a status dot. Offline is greyed, with its last-known sessions (kept in memory only). `needs_login` shows **Log in…**, `not_installed` shows **Install…** (M6-E), and `needs_update` shows **Update** (M6-E). Selecting a remote project asks that core for its sessions. Mirrored entries are never persisted, and `get_state` shows them with `machine`. Remote sessions open read-only in this PR: the tab bar shows, and a terminal shows "Connecting…" until M6-C. | `src/core/machines.odin`, new `src/core/machine_mirror.odin` (+ `_test`), `src/core/state.odin` (`machine` on Project, Open_Session, Tab), `src/core/state_wire.odin`, `src/core/state_read.odin`, `src/core/persist.odin` (skip mirrored), `src/core/sidebar.odin`, `src/ui_sidebar.odin`, `src/window_replica_test.odin`, GUIDE.md ("Projects, sessions and chats"), PROTOCOL.md (State snapshot: `machine`, `machines`) | Unit (< 1 s): id packing (0 unchanged, 2^40 refused, the 2^53 bound); merge and unmerge of a mirror (a remote delta changes only that machine's entries; dropping a machine removes them); persist never writes a mirrored entry; `get_state` redaction on mirrored confirmations. The replica's completeness test covers `machine` and `machines`. Scene `remote-sidebar.sh` (~30 s, `--via`): the remote opens a session with two shells, the local window lists them under the machine, the remote goes offline (greyed, still listed) and comes back. | One round | The other machine's projects and running sessions appear under its name in the sidebar, and grey out when it goes offline. |
| **M6-C. Remote terminals** (after B) | **Commands:** a `ui` command naming a remote id is forwarded on that machine's link, with the id unpacked and `"on_behalf":{"kind":"ui"}`. Its result comes back under the window's request id, and its state change arrives through the mirror before the result (Q9's order). The remote core runs it as `caller_may(on_behalf)` and never above `ui`. A link that is down answers `{"ok":false,"code":"machine_offline"}`. **New tabs and sessions on a machine:** the **+** menu and the palette act on the current session's machine, and New session has a machine picker when more than one is online. **Terminal streams relayed:** `term.attach` on a remote tab attaches on the remote and maps the window's channel to the remote's. `DATA`, `SNAPSHOT`, `RESIZE`, `CREDIT` and `FOCUS` pass through unparsed, and `term.detach` and the 2 s hidden-tab detach go through too. A link coming up again re-attaches every shown terminal, each from a fresh snapshot at its offset. **OSC 52 from remote terminals is ignored:** the remote's clipboard request is a `window.request`, which A already drops. | `src/core/machines.odin`, new `src/core/machine_route.odin` (+ `_test`), `src/core/commands.odin` (`on_behalf` in `Caller`, `caller_may`), `src/core/window_link.odin`, `src/core/term_stream.odin` (the relay), `src/term_view_stream.odin` (unchanged unless the test says so), `src/ui_toolbar.odin`, `src/palette.odin`, PROTOCOL.md §2 (`on_behalf`) and §5a | Unit (< 1 s): routing by id (local, remote, offline → `machine_offline`); `on_behalf` only lowers (a hub `ui` request carrying `control` can't change a user-only setting, and `on_behalf:none` is refused); the channel map (attach, detach, the link dropping mid-stream, re-attach); credit passes through. Scene `remote-terms.sh` (~40 s, `--via`): open a shell on the machine, type `echo hi`, and the window's screen hash equals the remote core's; resize; kill -9 the remote core, and after the supervisor relaunches it, the screen comes back; a remote OSC 52 leaves the local clipboard unchanged. Scenes `--changed`. | **Two security rounds** (forwarded `ui`, `on_behalf`, the relay) | Open a shell or a pi tab on the other machine from the sidebar and work in it as in a local tab. Close the lid and reopen it: the tab reconnects, with its screen. |
| **M6-D. No remote browser here** (after C; beside E; redone 2026-11-09: the user's decision that a machine's agents drive only that machine's browser) | A core viewed from another machine (its link is a hub) hosts no tabs there: `tab_host_up` is false, its agents' browser commands answer `browser_not_here` at once ("browser tabs run only on the machine they belong to…"), the rest `no_window`; nothing is sent. A core with no window ever (Linux) answers `browser_not_here` too. The local core drops a remote's `tab_host.call` and `tab_host.event` (as `window.request`), and the window makes no view for another machine's tab ("Shown on its machine only"). *Superseded:* P7 in CEF, the address classifier, forwarded ports (§13 Q4), screenshot bytes. | `src/core/tabhost_route.odin`, `src/core/machines.odin`, `src/tab_views.odin`, PROTOCOL.md, BROWSER.md, GUIDE.md | Unit (< 1 s): with a hub attached, every routed command is refused before anything goes to it (`browser_not_here` for browser ones); the hub's dropped message kinds; no view for another machine's tab. Scene `remote-terms.sh` gains: that core's `browser_open` answers `browser_not_here`. | One round | A pi on the other machine asked for a page says its browser is unavailable there instead of waiting. |
| **M6-E. Install, one-click update and setup** (after C; beside D) | **Install** (§8.4) when `machine_add` or **Install…** finds no core. If OS and arch match this Mac, it re-checks `core/current`'s DR and copies the Core.app with `tar -c … \| ssh … tar -x` into the remote's `core/<v>/` staging dir. Then it runs the remote's `deckhand-core-serve install` (M4-E: verify, quarantine (none over SSH), DR against its own signature, `current`/`previous` by rename). If OS or arch differ, it uses the release tarball and `.sig`, verified here and then copied; that is Linux's path, which M6-L4 supplies. **Update (§8.5):** a remote older than this Mac's core, or `needs_update`, shows **Update** on its row. A click installs as above, then sends `core_handover{to:"current"}` on the link (M4-E's §7.2, plus §7.3 if `holder_rev` changed), and the link comes up on the new core. No downgrades. A core outside Deckhand's folder gets the command shown and is left alone. **Harness setup on the remote** (as built, 2026-11-09: cut down): that core's checklist (id, state, command) comes in its `live.checklist` while a hub is attached, and Settings › Machines lists it under the machine, read-only, with **Copy** for each command (the user runs it in a shell tab there). Follow-up: the sheet opened from the row, `harness_install` forwarded as `ui`, and its run's terminal relayed. **As built:** every ssh goes through one builder (`ssh_argv`: the link's master, a Mux client for install, cleanup and linger, a page's Forward); the remote command is a fixed `sh -c '<script>' dh <nonce> [<version>]`; the hello's `machine.installed` gates Update (absent: command only); a Linux install runs `install --allow-hubs`, whose `machines-reachable.grant` the core takes once at start; Linux linger: **Keep running…** runs `linger --enable` there. | `src/core/machines.odin`, new `src/core/machine_install.odin` (+ `_test`), `src/core/holder_install.odin`, `src/core/core_versions.odin`, `src/coremain/main.odin`, `src/core/harness_install.odin`, `src/ui_setup.odin`, `src/ui_sidebar.odin`, GUIDE.md ("Updates", "Machines"), HARNESSES.md | Unit (< 1 s): the install plan (same OS and arch → copy; else tarball; a failed DR or `.sig` → refuse); the Update button's rule (older, below `CORE_MIN`, older generation, outside the folder → command only). Scene `remote-install.sh` (~60 s, `--via`): add a machine with an empty data dir, and it installs and comes up `online`; a fixture core with an older version shows Update; a click keeps the remote shell's pid and screen hash across the handover. | One round | Add the other Mac with nothing installed: Deckhand installs its core and the machine comes up. When this Mac updates, the other machine's row offers **Update**, and its sessions keep running through it. |
| **M6-F. The hub: Atlas, jobs and the bell; the flip** (after C, D and E) | **Atlas reaches every machine.** The mirror is in `get_state`, so Atlas sees remote sessions and jobs. Its commands on remote ids are forwarded with `on_behalf:{kind:"control"}`, and the remote applies `control`'s rules again. Remote Atlases stay on their machine and never reach back (§8.6). **Jobs and the bell:** the mirror carries each machine's `jobs` and bell entries. The local core raises a notification for a remote job that needs the user, or a remote bell entry, once per entry and naming the machine, because remote cores can't use `window.request` (§8.6). The Jobs tab groups runs by machine. **Last commit:** `remote_machines_default_on := true`. Settings › Machines leaves Experimental, and the setting stays as an opt-out. | `src/core/machine_route.odin`, `src/core/machine_mirror.odin`, `src/core/agent.odin`, `src/core/notify.odin`, `src/core/jobs.odin`, `src/ui_jobs.odin`, `src/core/commands.odin`, `integrations/pi/…` (Atlas's prompt: machines), docs/ATLAS.md, GUIDE.md ("Atlas", "Jobs", "The bell"), ROADMAP.md | Unit (< 1 s): Atlas's `control` on a remote id runs as `control` there (a user-only setting is refused); a remote needs-you job notifies once, and again only for a new run. Scene `remote-atlas.sh` (~40 s, `--via`): the local Atlas lists the remote's sessions and sends a prompt to a remote pi tab; a remote job that needs the user rings the local bell. After the flip, scenes `--all --shard i/3` (3 × ~2.5 min). | One round | Ask Atlas "what's running on the NUC?" and it answers from that machine's sessions. A job on the other machine that needs you rings the bell here. |

Sizes: A 1.5–2 weeks, B 2, C 2–2.5, D 1.5–2, E 1.5–2, F 1–1.5, so **9.5–12 weeks of work** for
Mac→Mac, reviews included. **Order:** A → B → C, then D and E side by side, then F. Elapsed with
D and E in parallel: about **8–10 weeks**.

**The Linux PRs** (after M6-A; independent of B–F, so L1 may start beside them if a worker is free):

| PR | Contents | Files (main ones) | Tests (time) | Review | What the user can try |
|---|---|---|---|---|---|
| **M6-L1. The core on Linux, without the holder** | `odin build src/coremain -target:linux_amd64` builds and runs. The ~13 type errors are fixed behind `when ODIN_OS`. `/proc` replaces `proc_pidinfo` (`/proc/<pid>/cwd`, the ppid in `/proc/<pid>/stat`) and `proc_listchildpids` (`/proc/<pid>/task/*/children`). `SO_PEERCRED` replaces `LOCAL_PEERPID`, and `trust` on Linux is the same user, with `peer_still` true (§8.3: no code signing). `src/coremain` gets a Linux platform file in place of the Obj-C shim: no banners (the hub raises them) and no App Nap. The updater and quarantine are off on Linux. The data dir is `~/.local/share/deckhand` and the runtime dir `~/.local/state/deckhand/run/` (0700, §8.4). **Sessions run without the holder** (`keep_sessions` forced off on Linux): PTYs are the core's children, as before M1. A core restart or update therefore restarts the remote's sessions, and pi and Claude resume from disk. CI gains an `ubuntu-latest` job that builds the core and runs `src/corewire`, `src/holderwire` and the core's portable unit tests. | `src/core/pty_posix.odin`, `src/core/socket_posix.odin`, `src/core/show_file.odin`, `src/core/harness_install.odin`, `src/core/core_handover.odin`, new `src/core/launch_linux.odin`, new `src/core/proc_linux.odin`, `src/trust/trust.odin`, new `src/trust/peer_linux.odin`, `src/core/platform.odin`, new `src/coremain/platform_linux.odin`, `src/coremain/serve.odin`, `.github/workflows/ci.yml`, DEVELOPING.md ("Building the Linux core") | The Linux CI job (~3 min: build, then unit tests). Locally on a Mac: `odin check -target:linux_amd64` for each core package, in `./build.sh test` (~20 s). By hand on the NUC: `serve`, then `--ctl get_state`, a shell tab, `connect`. | One round | Build on the NUC (or take CI's binary), add the NUC from the Mac with `--via`, and open a shell there. |
| **M6-L2. systemd and linger** (after L1) | `deckhand-core-serve install` on Linux writes `~/.config/systemd/user/deckhand-core.service` (`ExecStart=…/current/deckhand-core-serve serve`, `Restart=on-failure`, **`KillMode=process`**, so a restart never takes the sessions' processes with it), then runs `systemctl --user daemon-reload`. `connect` starts it with `systemctl --user start` when nothing answers, and the idle exit (§6) stays on. Install checks `loginctl show-user $USER -p Linger`. If linger is off, the machine row says *Jobs on this machine stop when you log out of it* and shows `loginctl enable-linger $USER`. It runs that command itself when polkit allows it (§8.4). | `src/core/launch_linux.odin`, `src/core/holder_install.odin` (install on Linux), `src/core/machine_install.odin`, `src/coremain/main.odin`, GUIDE.md ("Machines": Linux), DEVELOPING.md | Unit (< 1 s): the unit file's text; the linger parse. By hand on the NUC: log out, and a scheduled job still runs (linger); `systemctl --user restart deckhand-core` leaves a shell's process alive under `KillMode=process`. | None (config and docs, plus the tests) | Install on the NUC from the Mac: its core starts on demand and survives the SSH session ending, and its jobs run while the Mac sleeps. |
| **M6-L3. The holder on Linux** (after L2) | `src/holder` builds for Linux. A `poll(2)` loop with a `SIGCHLD` self-pipe replaces kqueue. Spawn is `forkpty` + `exec` (no TCC disclaim). **Re-exec keeps the keeper, as on macOS** (as built: one upgrade path for both OSes, ported rather than redesigned). The handoff's peer comes from `SCM_CREDENTIALS` (`SO_PASSCRED` on the giver's end before the fork); Linux has no pidversion, so `successor_image_allowed` trusts the holder's pid on a socket only the exec'd image holds, and the keeper kills a silent successor only while `getppid()` is still the holder. A keeper that adopts calls `listen()` again so `SO_PEERCRED` names it. Orphans are watched with a `pidfd` each in an `epoll` set: their exits are seen, their codes are not (-1). The code check is a file check: a regular ELF file of ours that other users can't write. The holder runs in its own transient scope (`systemd-run --user --scope`, `deckhand-holder-<rand>`), and so does a directly started core (a handover's successor: `deckhand-core-<rand>`), so stopping the core's unit never reaches the sessions; no user manager: spawned directly. The supervisor relaunches through `deckhand-core-serve launch` (the unit, else a scope); no window, so a window's SUPERVISE is refused. `keep_sessions` is back on for Linux, and §8.5's update keeps sessions there too. | `src/holder/holder.odin`, new `src/holder/sys_linux.odin`, `src/holder/spawn.odin`, `src/holder/upgrade.odin`, `src/holder/supervisor.odin`, `src/holder/relaunch.odin`, `src/holder/detach.odin`, `src/core/holder_client.odin`, `src/core/launch_linux.odin`, `src/trust/peer_linux.odin`, `scripts/check-holder-rev.sh` (bump to 6; its Linux exceptions dropped) | The holder's unit tests on the Linux CI job (~1 min): spawn, offsets, tails, a re-exec under load (5 upgrades, no gaps). `tests/linux-holder-smoke.py`: a shell's pid survives SIGTERM (adopted exactly) and kill -9 (the supervisor relaunches; from the tails) of the core, and `systemctl --user stop` of a core's service with `KillMode=control-group`. By hand on the NUC: `keep-sessions.sh`'s steps (restart the core, and a shell's pid is unchanged), and an Update from the Mac with a pi turn running. | **Two security rounds** (the holder, re-exec on a new OS) | Update the NUC from the Mac with a pi turn running there: the turn carries on. |
| **M6-L4. The Linux release artifact** (after L1; L3 joins when it merges) | On a tag, CI's `ubuntu-latest` job builds `deckhand-core-<v>-linux-x86_64.tar.gz` (`deckhand-core-serve`, the holder once L3 is in, the CLI and the integrations) and uploads it as a workflow artifact. `scripts/release.sh` downloads it, checks its sha256 against CI's log, and signs a `.sig` with the local Ed25519 key in today's manifest format (`cdhash none`). The key never goes to CI. It attaches both to the draft release. M6-E's tarball path verifies the `.sig` on the Mac before copying it over. `aarch64` comes later (Q5). | `.github/workflows/ci.yml` (or a new `release-linux.yml`), `scripts/release.sh`, `scripts/check-release-build.sh` (the Linux binary: no hook strings), `src/core/machine_install.odin`, DEVELOPING.md "Releases" | `release-checks.sh` on the tarball (< 10 s); M6-E's install plan with a fixture tarball and `.sig` (a bad `.sig` is refused). Release only: install the draft's tarball on the NUC from the Mac. | None (release tooling) | Add the NUC with nothing on it: Deckhand downloads the matching core, checks its signature, installs it and comes up. |

Sizes: L1 1.5–2 weeks, L2 0.5–1, L3 2–2.5, L4 1, so **5–6.5 weeks** for Linux, against §10's
earlier 2–3. The holder (L3) is most of the gap: §10's figure assumed the core and holder were
nearly portable, and the holder is not. **Build order:** L1 → L2 → L3, with L4 after L1 (it picks
up the holder once L3 merges). Between L1 and L3 the Linux core on `main` runs without a holder,
which is a step in the build, never a release.

**The release gate (decided 2026-11-09):** no Deckhand release carries M6 until M6-A to F **and**
L1–L4 are all merged, the holder port (L3) included. Linux ships working in full or not at all.

**Total for M6: about 14.5–18.5 weeks of work** (Mac→Mac 9.5–12, Linux 5–6.5). §10 estimated
9–14. With L1 built beside B–F, elapsed to the release gate is about 11–14 weeks.

**Riskiest parts:**
- **M6-C, forwarded `ui`.** A remote id carries the user's `ui` to another machine. `on_behalf`
  must only lower it, and a hub request must never run as the remote's `internal`. Both review
  rounds attack routing by id: a forged packed id, a local id forwarded, a remote id run locally.
- **M6-A, the hub door.** It is a second way to `ui` on every core, so it gets the window door's
  checks in the same order, with the core's identifier. On Linux it is the same user only,
  as §8.3 states. After review round 1 it is also closed by default (Settings › Machines › *Allow
  other machines to connect to this one*), wants a root-owned `sshd` ancestor, and refuses its own
  core (`--core`). **M6-E note:** the install over ssh turns `machines_reachable` on for a Linux
  core (it has no window to do it); **M6-L1 note:** the sshd check needs `/proc` there
  (`proc_look`), and until then a Linux core refuses every hub.
- **M6-D, the address classifier** (superseded 2026-11-09): no remote page runs in the local CEF,
  so there is no classifier and no DNS-rebinding residual (§8.2, §8.3).
- **M6-B, the mirror.** A remote delta must change only that machine's entries, and a mirrored entry
  must never reach `workspace.json`. Otherwise a restart restores a remote session as a local one.
- **M6-L3, the holder on a new OS,** and `KillMode`. Under systemd's default, stopping the core's unit
  would kill every session.

**The first PR, concretely (M6-A).** Branch off `main`. Begin with the unit tests for the registry
and the `ssh` argv in `src/core/machines_test.odin`, then `connect` in `src/coremain/main.odin`,
bytes only: stdio ↔ `core.sock`. Next the `hub` branch of `window_hello_check`
(`src/core/window_sock.odin`) with `trust.CORE_IDS`, then the local spawn on a `socketpair` and
`transport_sock`. `tests/scripts/remote-link.sh` follows `tests/scripts/two-process.sh`: a second
`serve` with its own `DECKHAND_DATA_DIR` and `DECKHAND_RUNTIME_DIR`, and `machine_add` with
`via` set to `build/deckhand-core-serve connect`, run under that pair. Done when the scene shows
`online`, then `offline` after kill -9, then `online` again, and the dropped `window.request` is
asserted.

**Decided by the user (2026-11-09)** (Q12 and Q13 in §13):
- **A remote Mac with its own window open.** The hub and that Mac's window would both want to be
  its one window (one window per core until M7). **The newest connection wins,** as for two
  windows today. The other side shows *Viewed from <machine>* with **Take back**. M6-A builds it.
- **Linux scope.** The release waits until Linux works in full, holder included: the gate above.
- **Screenshots.** The bytes come back in the reply, with no `file.read` (§8.2 changed).

---

## 11. Risks

| # | Risk | Mitigation |
|---|---|---|
| R1 | Snapshot fidelity, two-emulator determinism, **GHOSTSNP v1 has no compatibility promise** | S1 measured it exact. Resize is sequenced by offset. Formats are listed in hello, with a VT `inexact` fallback, and a round-trip test runs on every libghostty bump (§5.5). |
| R2 | `ui` and holder ownership over sockets | §5.3. Mutual DR checks from M4, on the self-signed identity until D0 (§5.4: anti-accident, not anti-attacker). Security review rounds. |
| R3 | TOCTOU between checking the `UPGRADE` file and `execve`. S2: `execve("/dev/fd/N")` fails on macOS, and a path swap runs. | **The keeper-gated handover** (§7.3 step 4): the masters and key go only to an image whose live audit token passes the DR, so a swapped image gets the pid but no terminals. The core re-checks the holder's DR (P9). |
| R4 | A new holder image crashing | Dry-run resume on dup'd masters; the keeper adopts orphans with exit codes (`NOTE_EXITSTATUS`, S2); rare `holder_rev` bumps; upgrade-under-load tests |
| R5 | Ad-hoc M1 and self-signed M4: same-user code can drive the holder and the core | Stated (§5.4, GUIDE.md); ends at D0, a one-line change |
| R6 | Ad-hoc TCC re-prompts and silent Full Disk Access loss | Ended for self-signed builds: their DR is stable across builds (`scripts/sign.sh`). Ad-hoc builds still re-prompt, documented. |
| R7 | M1's closed-app gap | Hooks must fail safe; the read-only guard never needs the socket (checked in M1); M4 closes the gap |
| R8 | Bundle-relative paths under live sessions | Everything lives in `core/<v>/`, collected only when unused |
| R9 | Moving ticks off `frame()` changes scene timing | M2 keeps calling `core_tick()` from `frame()` until M4, and a timer runs it only when no frame has run for 50 ms (M2-C), never inside `frame()` or a modal loop |
| R10 | Remote: Linux build, linger, SSH quirks | Its own PRs (§10.4). Linux units use `KillMode=process`. (The CEF address checks and their DNS-rebinding residual went with remote browser tabs in the local CEF, 2026-11-09: §8.2, §8.3.) |
| R11 | Scope | Every step ships on its own |
| R12 | S2 ran only on macOS 26.6.2 (the minimum is 14) | Run S2's programs on 14 and 15, plus Force Quit and logout, before M1's PR B ships (§10.1) |
| R13 | An unfinished over-limit sequence (a large OSC 52) blocks snapshots | A limit sized to the largest accepted sequence, retry after ground, VT `inexact` at a handover |
| R14 | The replica drifts from the core's State (a UI write that bypasses commands, a missed delta) | The completeness test (M3-E) and the per-step divergence check in every scene (M3-F) |
| R15 | A web page's events reach the core with the user's `ui` capability | The `tab_host` caller, answers and records only (M3-G, Q10) |
| R16 | The 200-file move collides with other work, or hides a hand edit | It is scripted and checked by a verifier, and lands right after M2-A (§10.2) |

---

## 12. Testing (every new test runs in seconds; no run exceeds 3 min)

| What | How | Time | Layer |
|---|---|---|---|
| Holder wire | Golden vectors for the frozen subset (fail if one changes), a fuzz pass over the decoder, the `released-holder.json` diff | < 1 s | unit |
| Holder behaviour | An in-process holder and a fake core over a socketpair, with `/bin/sh` children: spawn, input, pixel resize, signals, exit-after-output, offsets, tail cap, backlog, `REFUSED` cases (attached, floor, secret), ping timeout, the HMAC key only after a check | ~3 s | unit |
| Holder re-exec | A real holder with 6 children printing counters, upgraded 5 times under load and mid-input. Checks: pid and parent unchanged, offsets continuous, no lost or split input; signal dispositions and mask reset (a child's `sigreport`); a failed dry run leads to drain; `execve` failure; the new image killed at once, or a swapped binary (wrong identifier) → the keeper refuses the fds and adopts (`degraded`, `exit(3)` reported as 3) | ~15 s | unit |
| Grow-only API | Generated schema against `released-v1.json` | < 1 s | unit |
| Skew, floors, auth decisions | Pure table tests: `skew_check`, `peer_allowed` (DR, floor, successor secret, dev or ad-hoc mode), window floor | < 1 s | unit |
| MAC'd files | A tampered or truncated `tokens.json`/`handover.json` fails closed; a read-only tab is stopped | < 1 s | unit |
| Release build | `release.sh` checks: no hook strings, no env-override strings, entitlements as listed, library validation on (D0+); the current release's updater installs the new zip | ~1 min | release only |
| Snapshot and determinism | S1's harness (`tools/vt-snapshot-spike`) as a unit test: 9 cases × random snapshot points, mid-escape and mid-UTF-8, resizes at the same offset, **compared by screen hash**; the formatter fallback's known gaps asserted as `inexact`; an encode failing over the continuation limit, then succeeding after ground. ~11 s in the spike; the unit run uses 10 points per case. | ~3 s | unit |
| libghostty bump | Old-encode/new-decode round trip of the corpus (snapshots from the previous version kept in `tests/vt-corpus/`) | ~2 s | unit, on bump |
| Handover | Scene: a test-mode core, 6 fake terminals, 5 handovers under load. Checks: screens `exact`, no replayed query replies, tokens reconnect (pi reconnect, Claude ancestry). Variants: kill -9 the core (`inexact`); kill -9 the holder; a new core crashing twice (rollback, `SUPERVISE`) | ~40 s | scene |
| Downgrade lock | A pre-M1-style `instance.lock` EX taker fails while a holder lives | < 1 s | unit |
| Core boundary (M2) | `check-core-boundary.sh` over `src/core` and `src/holder`, plus a planted forbidden import in a temporary copy | < 1 s | unit |
| Hidden window (M2-C) | 20 MiB of output, a status change and an exit while hidden; state current, screen hash equal when shown | ~25 s | scene |
| Replica (M3) | Encode → decode → encode of populated states; a type-info walk fails on an unlisted `State` field; command JSON round trips | < 1 s | unit |
| Divergence (M3) | In test mode, after every script step: replica = core State, and each shown tab's screen hash = the core's | in every scene | scene |
| No window (M3-G) | `detach_window`, then every routed command answers `no_window`; reattach restores pages | ~15 s | scene |
| Window attach | Close the window, output continues, reopen, compare | ~30 s | scene |
| Remote | A second core with its own dirs via `--via 'deckhand-core connect'` (no sshd): install, caps (`window.request` refused, OSC 52 ignored, a loopback URL blocked), reconnect | ~30 s | scene |
| launchd, real signing | S2's manual checks; `sign-dr.sh` (M4-A) with the self-signed identity; one nightly scene on a self-signed build (a Developer ID one from D0) | — | nightly |

Test builds keep the hooks and use per-test dirs; they skip DR checks as ad-hoc builds do (§5.4).

---

## 13. Open questions

| # | Question | Proposed default |
|---|---|---|
| Q1 | Should enabled job schedules keep the core alive, or start it at login (M5)? | Yes, from M5 |
| Q2 | Quiet period before an idle core exits | 10 min, not a setting |
| Q3 | A shortcut for Quit Deckhand and Stop All Sessions | Menu only |
| Q4 | Automatic `-L` forwards for remote `localhost` URLs | Ask per port (moot since 2026-11-09: no remote page runs here, §8.2) |
| Q5 | First remote targets | macOS arm64, Linux x86_64 |
| Q6 | Several windows (M7): which window do agents steer? | The most recently focused |
| Q7 | Holder upgrades: automatic on a `holder_rev` change, or ask first? | Automatic, named in the release notes |
| Q8 | When D0 happens | **Decided (2026-11-08):** the user's timing; it no longer gates M4 (§5.4) |
| Q9 | Does the window wait for its own command replies? 104 window call sites use the result at once. | Yes: the core sends the state delta before the reply. In process (M3) the wait is nil; M4 measures it over `core.sock` and bounds it (250 ms, then the call shows as pending). |
| Q10 | Which caller do a page's own events (popups, dialogs, downloads) use? | A new `tab_host` caller: answers and tab records only, never `ui` |
| Q11 | Does a hidden window keep App Nap off while terminals produce output? Parsing then keeps up, but it costs energy. | Yes, while a terminal has had output in the last 2 s (M2-C) |
| Q12 | A remote Mac with its own window open: the hub and that window both want to be its one window (§10.4) | **Decided (2026-11-09):** the newest connection wins; the other side shows *Viewed from <machine>* with **Take back** |
| Q13 | Ship the Linux core before its holder? | **Decided (2026-11-09): no.** No release carries M6 until M6-A to F and L1–L4 are merged, the holder port (L3) included. L1 may still be built beside M6-B to F (§10.4). |

---

## 14. Credits and licence

The process roles, holder handover and adoption, generation plus grow-only API plus
released-schema test, credit flow control, the launchd detach and the remote model follow
**Herdr 2** ([herdr-core](https://github.com/herdrdev/herdr-core),
[herdr-app](https://github.com/herdrdev/herdr-app), Apache-2.0).

- **No code is copied.** Herdr is Rust; Deckhand is Odin. Deckhand reuses designs and two wire
  layouts: the holder frame `[kind u8][id u32 LE][len u32 LE]` and framed mode
  `[channel u32 LE][kind u8][len u32 LE]`. Message names follow herdr's. A wire format isn't code,
  and Apache-2.0 asks nothing for it. Credit herdr here and in PROTOCOL.md's framed-mode section.
- **If herdr source is ever translated line by line:** keep herdr's copyright notice in that file,
  add a "modified from herdr-core <path> at <commit>" line, and add the Apache-2.0 text to
  `THIRD_PARTY_NOTICES.md` with any upstream `NOTICE` (none at cd12ddd or 7fe7ac3; check again at
  copy time).
- **Where Deckhand deliberately differs:**
  - designated-requirement checks in both directions (herdr trusts any same-user `HELLO`);
  - holder re-exec with a keeper, instead of drain;
  - byte offsets;
  - HMAC'd state files;
  - Ed25519-signed core artifacts (herdr's manifest is checksum-only);
  - the core bundled in the app;
  - one-click remote updates;
  - programs never stall while no core is attached.
