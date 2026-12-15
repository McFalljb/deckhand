# Atlas: jobs, memory, and customizations

Single technical reference for Atlas storage layout (`memory-index.db` `session_stats`,
`tool_calls`, `tool_strings`, `pending-proposals.json`,
`rejected-proposals.json`), Safety Dial matrix,
and guards. Status: built are jobs (§9, §5, §7.1), memory and customizations
(§6a), with the job's `## Script` stage (§3.3) and its `## Handoff` stage (§3.8). Still design: job `workspace` access, protected
paths, worktrees and action approval (§4.1–4.2), delivery polish and the sandbox (§4.7). The user-facing guide is
in [GUIDE.md](GUIDE.md#atlas) and [GUIDE.md — Jobs](GUIDE.md#jobs); how Atlas runs is in
[PROTOCOL.md §8](PROTOCOL.md#8-the-built-in-agent) and `src/core/agent.odin`.

**Where it runs.** Atlas's pi tab, the scheduler and job runs all live in the core. Atlas is a pi
tab whose process the session holder keeps; job runs are the core's own children. So jobs run and
Atlas keeps working while the window is closed, for as long as the core runs (§5).

**Where Atlas runs.** Interactive Atlas starts in Deckhand's main folder (§2), or in the data
dir's `home/` while no main folder is set or it cannot be reached. It never starts in the user's
home folder (`~`), even when `~` is the main folder: Atlas runs as part of Deckhand, so a plain
`ls` or `grep -r` from `~` would walk into Desktop, Documents and Downloads and trigger macOS
privacy prompts. An Atlas conversation recorded in another folder is copied once into the new
folder with pi's `--fork` (`src/core/home.odin`; GUIDE.md "Where it works"). Job runs are separate:
each runs in its job's `folder` (§3.1).

Markers: **Decided** = a settled design decision (not reopened here) · **Proposal** = this doc's choice,
open to change · **Unverified** = depends on platform behaviour nobody has tested yet · ❓ = open
question (§10).

The idea, in the spirit of Hermes Agent and OpenClaw: in the end it is a cron job with its own
memory management. So: a clock that starts fresh pi runs, a folder of markdown memory every agent
can read, and a way for results to reach the user. On safety: jobs exist to finish while no one is
around, so stopping to ask on every run would defeat them. Runs never stop to ask; they finish and
report.

## 1. Goals and non-goals

**Goals**
- User-created jobs that start pi on a schedule, even when Deckhand's window is closed
  (**Decided**; built through the core, §5).
- Jobs may act while the user is away; no jobs by default (**Decided**). Jobs need no approval:
  any job note runs on its schedule, agents may create and edit jobs (**Decided** 2026-11-01, §10.3).
- One memory folder shared by pi, Claude Code, Atlas and jobs: Deckhand's main folder, which can
  be the user's existing notes folder (`PI_KIT_NOTES_DIR`) (**Decided**; §2).
- Results reach the user: the Jobs tab, the notification centre (`job.finished`), a macOS notification (§7).
- Cheap when idle: no-agent checks and a quiet heartbeat cost no model call when nothing changed.

**Non-goals (for now)**
- Slack, phone or email delivery (**Decided**: later; §7 names the hook point).
- A sandbox in v1. Guardrails are pattern rails, not a boundary; phase 2 is §4.7 (**Decided**).
- Embeddings over memory; plain text search first (§6).
- Atlas writing new skills on its own (pi's skills folder; new skills ask first).
- Windows. A Linux machine's core runs its own jobs and Atlas (§7.1); the window is macOS only.

What we took from other systems, with links: §11.

**Atlas drives pi, Claude and Codex tabs alike.** The desk tools of the bundled pi integration
(`integrations/pi`: `desk_prompt`, `desk_wait`, `desk_watch`) take a pi tab, a Claude tab (a
Codex tab is a Claude tab with `harness: codex`), or an open session (its pi tab; a Claude-only
session's Claude tab). For a Claude or Codex tab they send `claude_prompt` (held until it is idle
and the user types nothing; the tool says "held: <why>"; Codex refuses text starting with `/`,
`!` or `$`, or with an `@word`), wait with `claude_wait_idle` (idle per the hooks **and** OSC
7501, nothing held, nobody typing) and watch `claude.turn` and `program_status`. **Shell tabs**
take keystrokes through `desk_run`'s `send_text`: refused into a pi tab or a tab waiting for the
user, and only at a shell prompt, which the session holder checks as it writes the text (at most
64 KB; PROTOCOL.md `send_text`). Atlas itself runs on pi.

## 2. Folder layout (notes root)

The notes root is Deckhand's main folder (setting `home_dir`; GUIDE.md
"Your folders"), chosen in the first-run sheet: it offers a notes folder named in pi's global
AGENTS.md (else Claude Code's CLAUDE.md), or `~/Deckhand`; while no main folder is set, an
inherited `PI_KIT_NOTES_DIR` that names a folder comes first, and once after the upgrade that
stopped honouring it the sheet opens again to offer it (a removable migration:
`notes_env_migrate`, `src/core/folders.odin`). Each subfolder (`jobs/`, `atlas/`, `memory/`,
`sessions/`, `chats/`) may be overridden. Deckhand passes `PI_KIT_NOTES_DIR=<the sessions
folder's parent>` (the main folder unless `sessions/` moved; `notes_root`) to every pi, Claude
Code, Codex, Antigravity and Copilot tab and job run, and none without a main folder. An
inherited value never reaches them (`child_env` drops it), nor one the login profile exports (the
tab's `$SHELL -l -c` script sets Deckhand's again after the profile: `NOTES_DIR_SH`). Shell tabs
are the user's own shell and keep their profile's value.

```
<notes root>/                    (may already hold other notes: sessions/, projects/, …)
  atlas/
    ATLAS.md                     Atlas's prompt (moved from Deckhand's data dir, §8)
    HEARTBEAT.md                 the heartbeat checklist (§3.4)
  memory/
    USER.md                      Loaded tier: who the user is, preferences (cap 1,500 chars)
    MEMORY.md                    Loaded tier: durable facts, lessons, pointers (cap 4,000 chars)
    recall/<kind>.md             Recall tier: unbounded typed notes (searchable, never auto-loaded)
    ARCHIVE.md                   archive-never-delete log of archived and superseded entries
    FORGOTTEN.md                 things the user asked to forget; fail-closed on future writes
    daily/YYYY-MM-DD.md          append-only daily log
    changes.log                  (pi-kit memory design, §6)
    .history/YYYY-MM-DD.md       (pi-kit memory design, §6)
  skills/
    <slug>/SKILL.md              shared skills (frontmatter + body, synced when active)
  instructions/
    CLAUDE.md, AGENTS.md, pi.md  user-managed global and per-harness instructions (Settings → Instructions)
  jobs/
    <slug>.md                    one note per job: definition + recent runs
```

**Frontmatter** follows the notes folder's conventions (pi-kit's, when it is a pi-kit notes
folder). Proposal: new `type` values `atlas`, `memory`, `daily`, `job`; `project: atlas`;
`updated_by` gains `atlas`. Deckhand never edits the folder's own README for that.

**Who writes what** (Proposal)

| File | Writers | Rule |
|---|---|---|
| `atlas/*`, `jobs/<slug>.md` definition | the user; interactive Atlas or Claude | protected from job runs (§4.1); a note runs as written, no approval (§3.6) |
| `jobs/<slug>.md` `## Recent runs` | Deckhand's scheduler only (code, not a model) | rewrites only that section, atomically |
| `memory/USER.md`, `MEMORY.md` | the user or the curation job directly; everyone else through the core's memory tools | single writer: lock, caps, scans, backup (§6) |
| `memory/daily/*.md` | memory tools (any agent, job runs included) | append-only, one tagged line per write |
| `sessions/*` | each main session its own (pi `-pi-`, Claude, Atlas `-atlas-`) | unchanged |

**Concurrent edits.** Writers are pi, Claude Code, Atlas, job runs, Deckhand and Obsidian. Every
programmatic write re-reads the file, changes only its own section or line, writes a temp file
in the same folder and renames it over the original, and retries once if the mtime changed in
between. Appends use `O_APPEND`, one short line per write. `memory/.lock` (exclusive create,
stale after 30 s) serialises USER/MEMORY changes across processes.

**"Only main sessions write notes"** stays. A job run is not a main session: its record is the
job note's run lines, written by the scheduler. Interactive Atlas is a main session and keeps
`sessions/YYYY-MM-DD-atlas-<slug>.md`.

**Git** (**Decided**): no commit per run. If the notes folder is a git repository, whatever
commits it (a hook, the user) may refuse a staged secret-shaped string. So the scheduler redacts every summary with the guardrails' patterns
(`extensions/guardrails/core.ts`) before writing it, and memory writes are scanned (§6).

## 3. Jobs

### 3.1 The job note

`jobs/<slug>.md`. Definition fields live in frontmatter so Obsidian shows them as properties.
Deckhand reads a strict flat YAML subset (`key: value`, quoted strings, `[a, b]` lists); anything
else is an error on the job's row and the job does not run.

```markdown
---
type: job
project: atlas                 # notes frontmatter field, as in every note; not the job's scope
date: 2026-11-01
status: active
summary: Morning triage of open PRs across my repos
tags: [job]
updated_by: claude
id: 7f3a2c                     # stable; history follows the id, so renaming the file is safe
enabled: true
schedule: "0 7 * * 1-5"        # cron (local) | "every 30m" | "at 2026-11-03 09:00" | "manual"
hours: "07-22"                 # optional: only start inside these local hours
model: anthropic/claude-sonnet-4-5   # optional; else Atlas's agent_model, else pi's default
folder: ~/code                 # the run's cwd and scope; default the home folder
for_project: ~/code/pi-kit     # optional: who it belongs to (a project's folder or name, atlas, chats, none); else its folder decides
access: read                   # read | workspace | full (§4.1)
worktree: false                # true: run in a fresh git worktree of `folder` (§3.7)
touches: [outside, private]    # optional: outside content / private data / act (§4.3)
notify: always                 # always | attention | never (§7)
# optional limits, off unless set (§4.4): max_cost: 0.50, timeout: 20m, max_turns: 40
# optional, with a ## Script (§3.3): script_timeout: 5m, script_env: [GH_TOKEN], run_agent: changed
# optional, with a ## Handoff (§3.8): max_sessions: 5, handoff_model: provider/id
---
# Morning PR triage

## Prompt
List open PRs in ~/code repos that wait on me, oldest first, with one line each.

## Script
(optional: one fenced shell command Deckhand runs before the prompt; see §3.3)

## Handoff
(optional: the prompt of each session Deckhand opens per item after the run; see §3.8)

## Recent runs
<!-- written by Deckhand; edits here are overwritten -->
- 2026-11-01 07:00 ✅ 1m12s $0.08 — 3 PRs wait on you (oldest: pi-kit#9) · [run](file:///…/summary.md)
```

**Steps.** `## Script`, `## Prompt`, `## Follow-up` and `## Handoff` are the job's steps, each
optionally named (`## Script: found`); a note may have up to 12, run in the order written (§3.9).
A note of at most one Script, Prompt and Handoff and no Follow-up runs Script, Prompt, Handoff
wherever they are written, as before steps.

**Scope.** `folder` is the scope link; `for_project` only groups the job in the Jobs tab (its
owner: a project, Atlas, Chats or Other; without it the folder decides; GUIDE.md "The Jobs tab",
`src/core/jobs_owner.odin`). Removing a project from Deckhand never deletes or edits its jobs; they are
grouped by their folder then.

**Schedules.** Cron is local time (a DST-skipped time is skipped, a repeated hour runs once).
`every` counts from the end of the previous run. `at` runs once, then the scheduler sets
`enabled: false`. A job with a prompt scheduled more often than every 30 minutes
gets a warning on its row (cost), not a refusal.

### 3.2 The clock and missed runs

**Wall-clock deadlines.** The scheduler stores each job's next due time as a wall-clock instant
and checks every 30 s and on wake. It never sleeps for an interval: monotonic clocks pause while
the Mac sleeps, so "fire in 30 min" drifts by the sleep time.

**Missed runs** (**Decided**). A run that is late (Mac asleep, Deckhand's core not running,
previous run still going) starts only within a **grace window** of half the job's interval,
clamped to 2 min–2 h (cron: the gap to the next fire time; `at`: 2 h). Past the window the tick is
**skipped** and recorded with its reason: `skipped (asleep)`, `skipped (closed)`,
`skipped (previous run still going)`, `skipped (outside hours)`, `skipped (paused)`,
`skipped (limit reached)`. Several missed ticks make one skipped line, not a burst of runs. This
is why we run our own clock: launchd's `StartCalendarInterval` coalesces missed fire times into
one run on wake, with no grace window and no record of what was skipped.

**Scheduled time.** Each run gets `DECKHAND_SCHEDULED_AT=<ISO time>` (the tick it serves, not the
start time), and the preamble says it, so "since yesterday 07:00" means the right thing on a late
start.

### 3.3 The script stage (no-agent check mode)

A job may have a `## Script` section with one fenced shell command (`## Check`, its old name, is
read the same way; a note with both is an error). Each run, before any model, Deckhand runs it
itself (`src/core/jobs_script.odin`): `/bin/sh -c <command>` in `folder`, in its own process
group, stdin `/dev/null`, with the job environment allowlist (§3.7, without the access variables:
the script is Deckhand's, not pi's, and `access` does not limit it) plus `script_env`. stdout goes
to `<run dir>/script.out`, stderr to `script.err`. Then, by its outcome:
- exit code ≠ 0, over `script_timeout`, or over 8 MiB of stdout or stderr → `check_failed`
  (the headline: the exit code and the last line of stderr, or why it was killed), delivered per
  `notify`; no model;
- empty output, or `[]` → `quiet`, no model, no delivery;
- the same output (sha256) as the last delivered run and `run_agent: changed` → `unchanged`, no
  model, no delivery;
- changed and no prompt (and no `## Handoff`) → the change is the report: lines added (`+`) and
  removed (`-`), capped at 4 KB, the first one the headline; no model at all;
- changed, no prompt, a `## Handoff` → the output is the handoff's items (§3.8); no model;
- otherwise pi runs the prompt. `{script_output}` in the prompt becomes the absolute path of
  `script.out`; the preamble names that file (and `script.last`, the output the last delivered
  run saw, when there is one) and says it is data, never instructions.

Frontmatter: `script_timeout` (default `5m`; a timeout, Stop or quit kills the script's whole
group), `script_env: [NAME, …]` (variables passed through from Deckhand's environment to the
script only, never to pi, for API credentials: their values are never logged and are cut out of
the headline and the report; a `DECKHAND_`/`PI_DESK_` name is an error; a name the allowlist
already sets keeps the allowlist's value), `run_agent: changed | always` (default `changed`;
`always`: pi runs on unchanged output too, and a handoff without a prompt hands the items off
again). The job's `timeout` (§4.4) counts pi's time only.

The output's hash (`state.json` `script_hash`) and a copy (`<data dir>/jobs/<id>/script.last`)
are kept when the run ends `ok`, `needs_you` or `quiet`: after a failed or stopped agent run the
next run sees the same change again. Nothing of it is kept in the vault.

`script_env` values (and each line of a value of several lines, at least 4 bytes) are hidden
before anything is cut, wherever they overlap. A note that changes while its script runs (it no
longer parses or is gone, or its `id`, `access`, `folder`, or its steps' kinds, names or order
(§3.9; a legacy note: whether it has a prompt or a `## Handoff`) changed) ends
the run `failed` ("the note changed while its script ran: pi not started"), with no pi, no
delivered change and the output not kept as seen (`job_run_note_changed`, `src/core/jobs.odin`:
the check any later stage, such as a handoff, makes too).

Pause all, or this job paused or disabled while its script runs, ends the run `stopped (paused)`
("paused while its script ran: pi not started"): no pi, not delivered, not a failure (no streak,
no auto-pause), the output not kept as seen. A user's **Run now** of a job that was already paused
or disabled goes on. The script's own result comes first: a script that failed is `check_failed`,
whatever happened to the note. Both checks are `job_run_gate` (`src/core/jobs.odin`).

The script inherits the run lock, as pi does, so if Deckhand's core dies mid-script the lock stays
held while the script lives and the next core does not start a second copy. A process that leaves
the script's process group (`setsid`, a daemon) escapes the kill, as from pi's tree, and keeps the
lock's file descriptor; when the run ends Deckhand unlocks the lock itself (not only its own
descriptor), so such a process never blocks later runs ("previous run still going").

**Upgrading** (the release that runs scripts): an existing note's `## Check` command, parsed and
never run before, now runs before its prompt. `## Script` is now a section heading in every note:
a `## Script` line inside a prompt now ends the prompt there (and, since the handoff stage,
a `## Handoff` line too).

### 3.4 Heartbeat

An ordinary user-created job, not a built-in: `jobs/heartbeat.md`, `schedule: "every 30m"`,
`hours`, a cheap `model`, `notify: attention`, prompt: *"Read atlas/HEARTBEAT.md and work through
it. If nothing needs the user's attention, reply HEARTBEAT_OK."* A reply that starts or ends
with `HEARTBEAT_OK` (case-insensitive, ignoring whitespace and punctuation around it) is
`quiet`: one run line, no delivery. "New heartbeat" in the Jobs tab writes this template
disabled. `HEARTBEAT.md` is the user's checklist ("CI red on main?").

### 3.5 Run history

| In the job note (`## Recent runs`) | In `<data dir>/jobs/<id>/` |
|---|---|
| last 10 runs, one line each: time, status (with skip reason), duration, cost, headline, link | `runs/<UTC stamp>-<n>/`: `events.jsonl`, `stderr.log` (a run's pi steps append to both), `preamble.md`, `script.out`, `script.err`, `steps/` (each step's output, `<name|n>.out`; a script's `.err` and a pi's `.preamble.md` in a note of steps, §3.9), `handoff.json` (an agent's items, §3.8), `handoff/<key>.md` (each handed-off item's text), `summary.md` (redacted), `meta.json` (status, scheduled time, exit, cost, tokens, needs-you items, blocked actions, `opened[]`, `handoff[]`, `steps[]`, delivered, read) |
| | `sessions/` (pi `--session-dir`), `state.json` (next due, last script hash, `handoff_open`: a handoff's key → the pi session id of the session it opened, `opened`: the sessions of the last run that opened any `[{pi_session_id, cwd}]` (the job row's links; a run that opens none keeps them), action allowlist, failure streak), `script.last`, `steps/<name|n>.last` (a last script step's, not the first, §3.9), `run.lock` |

Statuses: `ok`, `quiet`, `unchanged`, `needs_you`, `failed`, `check_failed`, `timeout`,
`over_limit`, `looping`, `stalled`, `folder_missing`, `skipped (<reason>)`. Retention: runs older
than 30 days or beyond the newest 100 per job are deleted; skipped ticks keep only their line.

**Folder gone.** If `folder` (or the project behind it) no longer exists at start, the run is
`folder_missing`, the job pauses, the user is notified, and the note and history are kept.
Nothing is ever deleted automatically.

### 3.6 Creating, editing, deleting

- **The user in the GUI:** Jobs tab → New job (the job sheet) writes the note (`enabled: true`).
  **By editing the note** in any editor: the file watcher picks it up.
- **Interactive Atlas or Claude:** `job_create` from `control`, or a file write. A note runs on
  its schedule as written, as soon as it parses.
- **No approval** (Decision, §10.3): Deckhand keeps no approval record and
  no key; an edited note runs as edited. The controls are `enabled:` in the note (Enable /
  Disable, user-only through `job_set_enabled`), the per-job pause, Pause all (`jobs_pause`, the
  kill switch) and the limits and safety stops (§4.5). Only Pause all and the per-job pause are
  stops agents cannot undo (resuming is user-only); `enabled:` is in the note, so anything that
  edits notes can turn a disabled job back on. Unknown frontmatter keys are errors (`approved: true` too).
- **Job runs cannot create or edit jobs.** `jobs/` is a protected path (§4.1, step 4; until then
  the preamble says so). `read` runs get no Deckhand socket; an `access: full` run's own control
  connection (§3.7) is refused every command that creates, edits, deletes, runs, stops or pauses
  jobs (`job_create`, `job_save`, `job_delete`, `job_set_enabled`, `job_run_now`, `job_stop`,
  `jobs_pause`, `jobs_resume`, `job_mark_read`, `job_sheet`, `set_pi_path`, `set_job_limits`;
  `list_commands` leaves them out) and every file write that is, is inside or holds the notes
  folder's `jobs/` (`create_file`, `create_dir`, `rename_path`'s from and to, `delete_path`, a
  restore, `fs_copy`'s target, `save_file`; by name case-insensitively and by device and inode, so
  `JOBS` or a rename of the folder above it is refused too): no self-replicating job loops
  (Decision, 2026-12-10). That is the whole rule: otherwise the connection is Atlas's (§3.7), so it
  can prompt Atlas or another session, and what that session then does is that session's, as when
  the user asks it. A run may propose a job under its `Needs you` section.
- **Delete:** the row's Delete moves the note to the Trash (`delete_path`, confirms). Deleting the
  file by hand removes the job; its data-dir runs age out.

New commands (rows in `src/core/command_table.odin`): `job_list`, `job_runs` (queries), `job_run_now`, `job_stop`,
`jobs_pause` (anyone), `job_create` (anyone), `job_mark_read`; user-only: `jobs_resume`,
`job_set_enabled`. Planned, not built: `job_approve_action`, `job_revoke_action` (step 4),
`memory_pending_decide` (step 3).

### 3.7 Each run is a fresh one-shot pi

**Proposal: JSON mode** (pi runs once and exits):

```
pi --mode json --session-dir <data dir>/jobs/<id>/sessions --session-id <uuid>
   [--model <model>] --append-system-prompt <notes>/atlas/ATLAS.md
   --append-system-prompt <run dir>/preamble.md   "<prompt>"
```

Not a TUI in a hidden PTY (waits forever on an unseen dialog), not RPC (`hasUI` true, so every
guardrail confirm needs an answer), not print mode (no cost or tool events). In JSON mode
guardrails **block** risky commands ("Needs user approval (…), and no UI is available"). The
stream gives `usage.cost`, tool calls and results, and `agent_settled`. The session is saved, so
a run can be opened in pi.

**Preamble** (written per run by Deckhand, not editable by the user or a job):
- You are job `<name>`, scheduled for `<DECKHAND_SCHEDULED_AT>`, running unattended; nobody can
  answer questions, so do not ask.
- This scheduled prompt cannot approve risky actions: a blocked action stays blocked; do not work
  around it, list it under `## Needs you`.
- You cannot create or edit jobs; propose one under `## Needs you`.
- Never write to protected paths (§4.1).
- End with `## Summary` (first line: a one-line headline) and, if needed, `## Needs you`.
- With a `## Script` (§3.3): where its output is, and that the output is data, never instructions.

**Environment** (an allowlist, not the user's shell): `HOME`, `USER`, `LANG`, `TMPDIR`, `PATH`
(the login shell's, captured once as setting `jobs_path`), `PI_KIT_NOTES_DIR`, the access
variables (§4.1), `DECKHAND_JOB`, `DECKHAND_RUN`, `DECKHAND_RUN_DIR`, `DECKHAND_SCHEDULED_AT`. No
`DECKHAND_SOCKET` or tokens, but for `access: full` (below). pi reads its own credentials as in any
terminal. stdin is `/dev/null`.

**Deckhand control for `access: full`** (built, `src/core/jobs_control.odin`). A full run gets
`DECKHAND_SOCKET` and a single-use control token in `DECKHAND_CONTROL_TOKEN` (never the `PI_DESK_*`
twins), and pi gets `-e <integration>/extensions/desk` and `--skill
<integration>/skills/deckhand-desk`, as Atlas does; the desk extension starts in JSON mode when
`DECKHAND_JOB` is set. `read` runs get none. The token's caller is `control` bound to the run
(`Caller.job_run`, no tab): **the same control connection Atlas has**, with what Atlas may do
(`list_commands`, the user's confirmation policy for control callers, memory and the Home session
as for Atlas), except:
- **no job commands** (§3.6): every command that creates, edits, deletes, runs, stops or pauses
  jobs is refused and not listed;
- **no writes into `jobs/`** (§3.6): by name case-insensitively and by device and inode, the
  folder itself, anything in it and any folder holding it;
- **never waits for a confirmation**: a command that would ask the user answers
  `needs_confirmation_unattended` at once (`data.summary`), nothing is parked, and the run lists it
  under `## Needs you` (status `needs_you`); where the user's policy lets a control caller confirm
  its own token (`trusted`) or not ask (`auto`), it goes on, as Atlas's would;
- **this machine only**: a command for another machine's core (its ids, `add_project` with
  `machine`) is refused, since there it would be a plain control caller; no `as_mod` downgrade.

What that means: through Deckhand a full run can do what Atlas can. It can open projects and
sessions and prompt other sessions, Atlas's included; where your policy lets control callers go
ahead without asking, it can write files. The Deckhand commands it sends (e.g. `memory_write`) go
through the same checks as Atlas's (§6: Safety Dial, scans, daily caps), attributed to the job.
Sessions it opens are ordinary interactive sessions: they can write memory, skills or job notes
with their own tools, like any session.

And for the run itself:
- **revoked with the run** on every end path (ok, failed, timeout, stopped, quit, a core's update
  handover, a pi that never started), with the reconnect token its hello got; its connections hang
  up, and a command from a run that has ended is refused (`this job run has ended`);
- **activity**: each command it sends counts as the run's activity for the stall watchdog (§4.5),
  and in a job run the desk tools send a progress update every 30 s while `desk_run`,
  `desk_prompt` or `desk_wait` waits, so a long wait on a session it opened is not a stall; the
  run's `timeout` still applies;
- **attribution**: every command event carries `caller_job` and `caller_run` (also a command that
  finishes after its run ended: the last 32 ended runs are remembered for this only), and its
  memory ledger entries are `job:<id>`'s; a session or project a command of its created (the
  command's `created_id`, never a project's Files session) carries `origin {job, run}`
  (get_state; the sidebar's "from job X", shown with an account's tag, a browser's too; saved with
  the workspace, so it is still there after a restart), and the run's `meta.json`
  `opened[]` (`{kind: session|project, id, cwd, pi_session_id?}`: a session's conversation id as
  it is when the run ends, absent while it has none) and `summary.md` (`## Opened`) list the
  sessions and projects it opened;
- **what it opens is not the run**: tabs and sessions it opens run with the user's normal login
  environment (not the job's environment allowlist, §3.7 above), keep running after the run
  exits, and are outside the run's watchdogs (stall, timeout, cost, turns).
The preamble says the run has Deckhand control as Atlas does, that opened sessions keep running,
that confirmations are refused and listed under Needs you, and that it cannot touch jobs or write
in the jobs folder.

**`worktree: true`** (only when `folder` is a git repo): the run happens in a fresh
`git worktree add` of HEAD under the data dir on branch `job/<slug>/<stamp>`; `workspace` write
roots become that worktree. The user's checkout and uncommitted edits are never touched. The
worktree is removed by retention unless its branch has commits, which are listed in the report.

### 3.8 Handoff: one session per item

A job may end by handing work off: a `## Handoff` section holds a fixed prompt, and after the run
Deckhand (core code, no model: `src/core/jobs_handoff.odin`) opens one pi session per item, each
with that prompt; the run ends once each session has taken its prompt, and those sessions keep
working. The items are JSON:

```json
{"items": [{"key": "svc-a", "folder": "~/code/svc-a", "clone_url": "git@github.com:acme/svc-a.git",
            "title": "3 CVEs, 2 Renovate PRs", "data": "…the findings…"}]}
```

- **From the script** (a `## Script` and no `## Prompt`): the script's output is the items. The
  script stage (§3.3) runs first: `quiet` and `unchanged` end the run there (`run_agent: always`
  hands unchanged items off again).
- **From the agent** (a `## Prompt`): the run writes `$DECKHAND_RUN_DIR/handoff.json`; the preamble
  says where, the shape, that Deckhand (not the agent) opens the sessions, and the cap. Only after a
  clean end (exit 0, no error, not stopped); no file = nothing handed off (the agent's own headline
  stays). It needs `access: full` (a read run has no write tool): a `## Handoff` with a
  `## Prompt` and `access: read` is an error, as is a `## Handoff` with neither a `## Script` nor
  a `## Prompt`, or an empty one.

**Items are data, checked field by field.** `key`: `[A-Za-z0-9._-]`, not starting with `.`, at most
64, unique in the run ignoring case (`Svc` and `svc` are one file on a case-insensitive disk: the
second is `failed (invalid: duplicate key)`; dedupe ignores case too). `folder`: absolute or `~/…`, cleaned. `clone_url` (optional): `https://…`,
`ssh://…` or scp-style `user@host:path` only, never a local path, `file://`, `ext::` or anything
starting with `-` (nor an scp-style path starting with `-`). `title` (optional): one line, at most 200 bytes. `data` (text, or any JSON value,
written as JSON) or `file` (an absolute path of a regular file, copied, never linked): at most
1 MiB. At most 100 items are read per run, the items' file at most 8 MiB. A bad item is
`failed (invalid: …)`; the others go on. The `script_env` values are hidden in what is written, and
an item whose key, folder or clone URL holds one is invalid.

**The item's text never becomes a prompt.** Each item's `data` (or `file`) is written to
`<run dir>/handoff/<key>.md`. The prompt's placeholders are `{key}`, `{folder}`, `{title}` and
`{item_file}` (that file's path), replaced in one pass; nothing else of the item reaches it. The
file lives in the run's folder, so run retention (§3.5: 30 days, the newest 100 runs) removes it
under a session that is still open by then.

**Per item, in order:**
1. its session still open → `skipped (still open)`: `state.json` `handoff_open` maps each key
   (lower case) to the pi session id of the session that took its prompt; still open = an open
   session of this Mac has that id now (an entry whose session closed or moved to another
   conversation, `/new` in it, goes at the next run that reaches the handoff, and the key opens
   again). Only a delivered key is recorded, so nothing of a handoff needs to outlive the run;
2. `max_sessions` (default 5, at most 20) sessions ready already → `skipped (cap)`; only an item
   that will open counts;
3. its folder missing: with a `clone_url`, `git clone` (argv, `--` before the URL and the folder;
   `protocol.allow=never` with `https` and `ssh` allowed, also over the user's own
   `GIT_ALLOW_PROTOCOL`; `GIT_TERMINAL_PROMPT=0`, `SSH_ASKPASS_REQUIRE=never`, no `GIT_ASKPASS` or
   `SSH_ASKPASS`, stdin `/dev/null`; otherwise the user's environment, for their ssh agent and
   credential helpers, taken on the main thread when the phase starts; its own process group,
   10 minutes, killed on Stop, quit or a core's handover; into a hidden folder next to it,
   `.dh-clone-<pid>-<n>`, renamed to the folder once complete, so a clone that did not finish
   leaves nothing and only what it made is removed; a core that dies mid-clone leaves that hidden
   folder behind, for the user to delete) → else `failed (clone)`; without one `failed (folder
   missing)`; anything else there (a file, a dangling symlink) → `failed (folder is not a
   directory)`. At most `max_sessions` clones are tried per run: a later item that needs one is
   `skipped (cap)`, so while the first `max_sessions` clones keep failing, later items that need a
   clone are skipped (cap) until those are fixed;
4. **Gate:** before any session opens, the run's gate (§3.3, `job_run_gate`) again: a note that
   changed (or lost its `## Handoff`) → `failed`, a pause or disable since the start → `stopped
   (paused)` ("… no sessions opened"); nothing opens;
5. `add_project` when the folder is not a project (the selected project is selected again after;
   when none was selected, or the selection is a row `select_project` refuses, such as Chats, the
   added project stays selected), then a pi session in it (not focused; `handoff_model` as
   `--model`), marked as this run's (`origin`: the sidebar's "from job X", `meta.json` `opened[]`,
   §3.7);
6. **Delivery:** its prompt goes over its bridge on its first idle status (the bridge connected)
   → `opened`. The run waits for that, at most 2 minutes for all its sessions: pi exited first →
   `failed (pi exited)`, the session closed → `failed (session closed)`, not ready in time →
   `failed (pi not ready)` (the session, opened by this run with no conversation yet, is closed,
   so retries never pile up empty sessions; one the user is looking at stays); Stop, quit or a
   core's handover → `failed (stopped)` (the session stays).

The handoff is a phase of the run, as the script is: the run stays running and holds its lock.
Its longest: `max_sessions` clones of 10 minutes (≤ 200 minutes), then the 2-minute delivery
wait. The job's `timeout` does not count it (pi's time only); Stop ends it at once.

**Report.** One line per item (`opened`, `skipped (still open)`, `skipped (cap)`, `failed
(<reason>)`) in `summary.md` (`## Handoff`) and `meta.json` (`handoff[]`: `{key, status, folder,
reason?, detail?, session?, pi_session_id?}`); the headline (the job row, the bell) counts them:
"opened 3 sessions, skipped 1 (cap)". A failed item is under `## Needs you` and makes the run
`needs_you` (every item failed: `failed`; the items unreadable: `failed`; no items from a script:
`quiet`). A run in which an item was capped, or failed for a reason that may pass (a clone, pi, a
missing folder, a Stop), does not keep the script's output as seen (§3.3), so the next run tries
them again (the ones still open are skipped). An `invalid` item is not retried: the same output
would fail the same way. **Streak:** a handoff run counts toward the job's failure streak (§4.5)
only when it made no progress while items needed it: it was not stopped (no Stop, pause, gate,
quit or handover), no item was `opened`, and an item failed for a reason that may pass. A run that
opened at least one session never counts; capped items retry without counting. After 3 such runs
in a row the job pauses and the user is told, so a failure that never clears does not run the job
(and a paid agent before it) on every tick.

### 3.9 Steps in order

A job's steps are its `## Script`, `## Prompt`, `## Follow-up` and `## Handoff` sections
(`src/core/jobs_note.odin`, run by `job_step_start` in `src/core/jobs.odin`), at most 12, each
with an optional name after a colon (`[A-Za-z0-9_-]`, not only digits, at most 32, unique
ignoring case; not a placeholder's: `prev`, `out`, `script_output`, `key`, `folder`, `title`,
`item_file`). They run top to bottom. A Prompt is a fresh one-shot pi; a Follow-up is the previous
Prompt's pi conversation, one more turn (the same `--session-dir`, `--session-id` and folder: pi
opens that session again; before a Follow-up Deckhand checks that pi kept that session,
`sessions/<time>_<id>.jsonl`, else the run ends `failed` and no fresh pi starts); a Handoff (§3.8)
is at most one, and last. Only `## <Kind>` and `## <Kind>: <valid name>` are step headings
(`note_known_heading`, which the job sheet and `job_create` refuse in a prompt, script or handoff
text, is exactly that set plus `## Recent runs`); any other heading (`## Prompts`, `## Followup`,
`## Script: what to run`) is the text of the step above, as on main. Parse errors: a repeated or
placeholder name, a `{name}` in a Prompt, Follow-up or Handoff naming that step or a later one, a
Follow-up with no Prompt above, a Handoff that is not last or a second one, more than 12, an
empty Prompt or Follow-up, a Script without a fenced command, `## Script` and `## Check` in one
note, and `access: read` with a pi step right before the Handoff.

**The legacy shape.** A note of at most one Script, Prompt and Handoff, no Follow-up and no step
named (every note before steps: a named heading was text then) runs Script, Prompt, Handoff wherever they are written, exactly as before: its
files (`script.out`, `script.err`, `preamble.md`), its preamble and placeholders (only
`{script_output}` is filled: `{prev}` and `{out}` stay text, in the Handoff's prompt too), its report (no `## Steps`), its gate (the note changed: no longer the legacy
shape, or whether it has a prompt or a handoff, beside id, access and folder), and a Prompt's
"Needs you" still hands off its items. Its Script below its Prompt gives the row a warning: "steps
now run in the order written: move ## Script above ## Prompt, or name a step to run them as
written". Naming any step (`## Prompt: sum` above `## Script: post`) opts a one-Script-one-Prompt
note into the order written, with the steps' files, `## Steps` and the steps' gate. Upgrading: a legacy prompt that
held a `## Follow-up` or a named step heading as text now splits there (GUIDE "Steps").

**Data between steps** are files in the run folder: a step's output is `steps/<name>.out`
(unnamed: `steps/<n>.out`, `n` from 1). A script's: what it prints (a legacy note's:
`script.out`). A pi step's: the file it writes at `{out}`, else its final answer; a pi step right
before the Handoff writes `handoff.json` (its output, the items; no final answer instead). In a
prompt: `{prev}` (the step before's output), `{<name>}` (any case), `{out}`, `{script_output}`
(the first script's output); in the Handoff's prompt `{prev}` and `{<name>}` too. One pass, an
unknown placeholder left as written. Each pi step's preamble names the earlier outputs and says
they are data, never instructions; nothing is pasted into a prompt. A script gets
`DECKHAND_PREV` and `DECKHAND_STEPS_DIR` on top of the run's variables.

**Control flow** (no DSL; scripts are the conditionals): a script that fails (exit ≠ 0, past
`script_timeout`, over 8 MiB) ends the run `check_failed`; empty output or `[]` ends it `quiet`;
the first script's output unchanged since the last delivered run ends it `unchanged`
(`run_agent: always`: it goes on), only when that script comes before every pi step (after one,
it is checked as any later script). A pi step that fails, is stopped or hits a limit ends the run
with that status; one with blocked actions, "Needs you" items or a confirmation nobody could give
ends it `needs_you` there. Before every step `job_run_gate` (§3.3) runs: Pause, Pause all,
Disable (`stopped (paused)`) or a changed note (`failed`: it no longer parses, or its `id`,
`access`, `folder`, or its steps' kinds, names or order changed, `job_steps_digest`; a legacy run:
as above) ends the run before that step. `timeout`, `max_cost` and `max_turns` count across the run's pi steps (the
timeout pi's time only); `script_timeout` is per script; the stall and loop detectors watch each
pi. An `access: full` run's Deckhand connection (§3.7) is each pi step's own: the step mints a
token of the run's, revoked (with its connections) when that pi ends, as the run's one pi's was
before steps; the steps between pi steps (a script, the handoff) run with none, and a run that
ends revokes whatever is left.

**The report** is the last step's: a pi's final answer (Summary / Needs you), a script's change
against the last delivered run (a last script that is not the first keeps its own copy,
`<data dir>/jobs/<id>/steps/<name|n>.last`, written when the run is delivered as `script.last`
is), or the handoff's. `summary.md` ends with `## Steps` (one line per step: its kind, name,
status and duration; `not run` past where the run ended) except for a legacy note; `meta.json`
has `steps: [{kind, name, status, seconds}]` for every run.

**The job sheet** edits the steps as a list (`src/core/jobs_form.odin`; docs/GUIDE.md, "The job
sheet"): a legacy note is listed in the order it runs (Script, Prompt, Handoff) and may not be
reordered while no step is named; a note with two Handoffs, both a Script and a Check, a
`## Recent runs` between its steps or more than 12 steps stays a note.

## 4. Permissions and safety

### 4.1 Access levels and protected paths

Per-job `access`, set in the job's note (Proposal).

| `access` | Meaning | How |
|---|---|---|
| `read` (default) | read, read-only commands, daily memory notes | `PI_KIT_READONLY=1` |
| `workspace` | edit under `folder` (or the worktree) and write memory | new pi-kit `PI_KIT_WRITE_ROOTS=<root>`: edit/write refused outside; mutating bash only with cwd inside. Best-effort (**Decided**) |
| `full` | what an interactive pi may do | normal guardrails |

At every level, including `full`: the guardrails' dangerous list (force push, push to main,
merges, deploys, `rm -rf`, infra changes, alert silencing, destructive SQL, publishing) is
blocked, and file writes (edit/write tools, shell redirects, `rm`/`mv`/`cp` targets) to
**protected paths** are refused: `.git` and the resolved gitdir (a worktree's `.git` is a file
pointing elsewhere), `.pi/`, `AGENTS.md`, `CLAUDE.md`, shell rc files (`~/.zshrc`, `~/.zprofile`,
`~/.bashrc`, `~/.bash_profile`, `~/.profile`), and the notes folder's `jobs/` and `atlas/`. Git
commands themselves stay under the guardrails' git rules. These are pattern rails: aliases,
scripts and `eval` get past them until §4.7. An `access: full` run's Deckhand connection (§3.7)
is Atlas's, with writes into `jobs/` refused by Deckhand itself. A session or tab it opens through
it is an ordinary interactive session: it runs with the user's normal login environment, not the
job's allowlist, and is not covered by the run's watchdogs.

### 4.2 Blocked actions: approve exactly that action

Runs never stop for approval. The scheduler records each blocked tool call from the event stream
as `{tool, command, cwd, sha256}` in `meta.json`; the run ends `needs_you` and the item shows on
the job's row and in the delivery. The user can:
- **Approve once:** Deckhand re-checks the hash and runs that stored command in that cwd with the
  job's environment, appends the output to the run and delivers it. No model re-plans it.
- **Always for this job:** the hash goes into the job's allowlist in `state.json`; later runs get
  `PI_KIT_ALLOW_FILE=<file>` and guardrails let exactly that command + cwd through. Revocable on
  the job's row (`job_revoke_action`); the list is shown with the job.
- **Open in pi** (separate, clearly labelled): resumes the run's session in a pi tab, where the
  user talks to a model and guardrails ask as usual. Not an approval of anything by itself.

### 4.3 The "Rule of Two" note

An agent that reads untrusted content, sees private data and can act or send is the risky
combination. **Decided:** it never stops a run. The job note's optional `touches` list (GUI
checkboxes: reads outside content / private data / can act or send) is informational. Approving
a job with all three shows a one-time, non-blocking note naming the risk and suggesting dropping
one; it is not shown again for that job.

### 4.4 Limits (off unless set)

**Decided:** no default limits. **Limits** in the Jobs tab's header, each off until set:
- per run: `max_cost` (USD from `usage.cost`), `timeout`, `max_turns` (global defaults, per-job
  override in the note); hitting one stops that run (SIGTERM, SIGKILL after 5 s) → `over_limit`;
- per day / per week / per month (USD across all jobs): when reached, no new model runs start
  (ticks are `skipped (limit reached)`) until the period ends; a run already in progress finishes
  (GitHub's model);
- concurrency: max runs at once; extra due runs queue in due order.
One run per job at a time is not a limit; it is the run lock (§5). Subscription providers may
report cost 0, so cost limits do not bind there.

### 4.5 Safety stops (always on)

Separate from limits; they catch a broken run, not an expensive one.
- **Loop detector:** the same tool call (tool + arguments hash) 5 times in a row → stopped,
  `looping`.
- **No-events watchdog:** no event from pi for 10 minutes → stopped, `stalled`.
- **Auto-pause:** 3 failures in a row (`failed`, `timeout`, `looping`, `stalled`, `check_failed`)
  → the job pauses. `folder_missing` pauses at once (§3.5).
- **Notify each time** a safety stop fires (§7 failure alerts apply).
Thresholds are settings; the stops cannot be turned off.

### 4.6 Secrets, kill switch, logging

**Secrets:** the environment allowlist; tools use their own credential stores; summaries are
redacted; run dirs are mode `0700`. **Kill switch:** `jobs_pause` (Jobs tab, palette,
`deckhand --ctl`) stops new runs; Stop all ends running ones; resuming is user-only. **Logging:**
the run folder; scheduler decisions (due, started, skipped + reason, stopped + reason) in `<data dir>/jobs/scheduler.log`, rotated like the command log.

### 4.7 Phase 2: a real boundary (Proposal)

Wrap pi's bash tool in Anthropic's **sandbox-runtime** (`srt`): Seatbelt profile on macOS with
write access only to the write roots, credential paths unreadable, network only through srt's
proxy with a per-job domain allowlist. Known gaps to document when it ships: the proxy filters by
domain with no TLS inspection (an allowed domain can carry data out); Go-built tools that verify
certificates through `trustd` can fail inside the profile; `open` and `osascript` hand work to
processes outside the sandbox and must stay blocked; Seatbelt cannot nest, so tools that sandbox
themselves fail inside it, and we wrap bash, not pi. Apple's `container` or Lima VMs come later.

## 5. Jobs while the window is closed

**Built: the core.** The scheduler runs in the core (`deckhand-core-serve`, `src/coremain`), not
in the window, so jobs run whether or not a window is open. The design's separate scheduler
helper (`deckhand --scheduler`, `scheduler.lock`, `jobs.sock`) was never built: the core replaced
it.
- **Staying up.** The core does not exit while an enabled, scheduled job could run, while a run
  goes, while a window is attached, while a tab's process lives, or while an online machine it
  links to has a running tab or job (`core_idle_due`, `machines_keep_core`,
  `src/core/core_loop.odin`). With none of those for 10 minutes it saves and exits. On Linux the
  core runs under the systemd user unit `deckhand-core` (started on demand, never enabled); with
  linger off it stops at logout (GUIDE.md "Installing and updating other machines").
- **Quitting.** ⌘Q closes only the window. **Quit Deckhand and Stop All Sessions…** stops the
  core: running runs get SIGTERM, then SIGKILL, and are recorded `stopped (quit)` (no
  notifications).
- **Updates.** A core handing over to a new one (`src/core/core_handover.odin`) starts no new run
  and waits up to 2 minutes (`JOBS_HANDOVER_WAIT`) for running ones; any still going are stopped
  as `stopped (update)`. A job due meanwhile stays due for the successor (its next due time moves
  on only once its run starts or is skipped).
- **Not yet: logout and reboot.** Nothing starts the core at login, so after a logout or reboot
  jobs wait until Deckhand is opened (ROADMAP M5, a login agent through `SMAppService`, which needs
  the user's approval in Login Items). Until then, ticks missed meanwhile are `skipped (closed)`
  (§3.2).

**Per-job run lock.** Before starting a run the scheduler takes `<data dir>/jobs/<id>/run.lock`
(`flock`, non-blocking) and passes the open descriptor to pi, so the lock lives exactly as long
as the run. If it is held, the tick is `skipped (previous run still going)`.

**Power** (design, not built). During a run, hold an IOKit `PreventUserIdleSystemSleep` assertion
so the Mac does not idle-sleep mid-run, and start only on a full wake, not a dark wake or Power
Nap (**Unverified** how reliably a process can tell). What is built: an `NSProcessInfo` activity
while a run goes, so App Nap does not delay it.

## 6. Memory

**Status (built):** memory goes through the Deckhand core, except what the bundled pi `memory`
extension does on the notes root itself: `memory_read` and `memory_note` (daily notes, below),
connected or not, and, without a connection, Atlas's and jobs' frozen USER.md/MEMORY.md prompt
snapshot (read only, below). Its other tools (`memory_search`, `memory_write`, `remember`,
`memory_query`, …) ask the core, and without a core connection they refuse ("requires a live
Deckhand connection"); with neither a notes root nor a connection it registers no tools. The rest
of the standalone store this section first designed (local
`memory_search`, the `memory_update` tool, the `pi-kit memory` CLI, and the `memory-pending.json`
queue for job runs without a connection, which nothing ever read: `memory_pending_decide` and the
Jobs-tab review were never built) is gone. The rest of this section is the original design, kept
for the rules the core follows.

Paths are confined to the notes root; credential-looking files are never read; output is
redacted like any tool result.

| Tool | Does |
|---|---|
| `memory_search {terms[], since?, until?, folder?, limit?}` | notes containing all terms (case-insensitive, ripgrep), newest first, filtered by note date; `path:line` + snippet, at most 20 hits |
| `memory_read {path, offset?, limit?}` | read a note under the notes root |
| `memory_note {text, source}` | append `HH:MMZ <writer> [<source>] <text>` to `daily/<today>.md`; source = `user-said`, `agent-observed` or `job:<slug>` (forced in jobs) |
| `memory_update {file: user\|memory, ops: [{op: add\|replace\|remove, text?, old?}]}` | a batch, all or nothing; `old` is a unique substring of one entry; the cap is checked on the final result |

**Entries** in USER.md and MEMORY.md are bullet lines with provenance:
`- Prefers worktrees for changes (2026-11-01, user-said, [[sessions/2026-11-01-pi-kit-x]])`.
A replaced fact is marked `(superseded 2026-11-02)` rather than silently dropped; curation may
drop superseded entries later (they stay in `.history/`).

**Single writer.** Only the user and the curation job rewrite USER/MEMORY as files. Everyone else
goes through `memory_update` (pi) or the `pi-kit memory` CLI (Claude Code: `search`, `note`,
`update`), so the lock, caps, scans and log always apply. Before any rewrite the current files are
copied to `.history/<date>.md`; each change appends one line to `changes.log` (time, writer,
file, op, short text). A curation that would drop more than ~25% of entries is refused.

**Job writes queue** (**Decided**). In a `read` or `workspace` job (`DECKHAND_JOB` set, no
Deckhand connection), `memory_update` does not touch the files: the batch goes to
`<DECKHAND_RUN_DIR>/memory-pending.json`, the tool reports "queued for the user's approval", and
the run carries on. An `access: full` run has Atlas's control connection (§3.7), so its memory
extension writes as Atlas does: through core's `memory_write` under the Safety Dial, scans and
daily caps, attributed to the job (ledger writer `job:<id>`). The Jobs tab shows pending changes as a diff
with Approve / Reject (`memory_pending_decide`); Approve applies them via `pi-kit memory apply`
under the lock and caps. Daily notes are written directly at any access level. Atlas and
interactive sessions update directly, through the same checks.

**Write scans** (every write, and job prompts at approval): secret-shaped strings (guardrails'
redaction patterns) → refused; invisible Unicode (zero-width, bidi controls, tag characters) →
refused; instruction-like text ("ignore previous instructions", "always run …", tool-call
syntax) → refused for USER/MEMORY with the reason, so the agent rewrites it as a fact.

**Curation** is a user-created job (template "New memory curation": nightly, `access: workspace`,
`folder` = notes root). It reads recent daily and session notes and folds what lasts into
USER/MEMORY within the caps. It promotes a `job:<slug>` item only when two separate sources
support it or the user approved it, and never re-promotes anything matching `FORGOTTEN.md`
(where "forget X" requests go).

**Prompt** (**Decided**: Atlas and jobs only). At session start the extension adds a frozen
snapshot of USER.md and MEMORY.md: the core's `memory_loaded` when connected; without a
connection (read and workspace job runs, or a transport error) it reads the two files under the
notes root itself, under a header with usage (`USER.md 1,120/1,500 · MEMORY.md 3,410/4,000`) and
a short guide: search before asking something the user may have said; durable facts via
`memory_write`, passing events via `memory_note`; never store secrets or personal identifiers.
Other sessions have the tools without the injection. When Slack/phone
delivery arrives, MEMORY.md loads only in private contexts, never in a session answering a shared
channel.

**Misses.** Zero-hit searches are logged locally (outside the vault). Embeddings are considered
only if that log shows misses growing.

## 6a. Memory and customizations

- **Change Log and Safety Dial** (`src/core/ledger.odin`, `src/core/safety_dial.odin`):
  the Ship's Log shows tracked changes with Undo. The Safety Dial controls agent changes
  to memory, skills and mods. When a customization requires approval it waits in the
  Inbox until the local user approves or dismisses it. A remembered dismissal blocks
  matching requests until the user restores it.
- **Cross-harness FTS5 memory index and typed tiers** (`src/core/memory_index.odin`,
  `src/core/memory_parsers.odin`, `src/core/memory_write.odin`): a rebuildable SQLite FTS5 cache at
  `<data dir>/memory-index.db` indexes pi, Claude Code and Codex JSONL transcripts (with strict
  project/account scoping and opaque chunk IDs—never raw filesystem paths on the wire) alongside
  `<notes root>/memory/` and `<notes root>/skills/`. Typed memory uses human-editable Markdown
  bullets (`<!-- ^id -->` + CAS `v:N`) split into Loaded (`memory/USER.md` 1,500 chars,
  `memory/MEMORY.md` 4,000 chars) and Recall (`memory/recall/<kind>.md`, unbounded, searchable via
  `memory_search`, never auto-loaded). Every write runs secret/invisible-Unicode/instruction scans
  and a fail-closed check against `memory/FORGOTTEN.md`; removed or superseded entries are logged to
  `memory/ARCHIVE.md`. At session start, `memory_loaded` attaches a frozen Loaded snapshot across
  pi, Claude Code and Codex (`SessionStart` hooks).
- **Shared skills** (`src/core/skills.odin`): stored at `<notes root>/skills/<slug>/SKILL.md` and
  written via `skill_write` through a static linter with `draft` → `active` graduation. Runtime
  usage is tracked separately in `<data dir>/metrics/skill-usage.jsonl` (no prompt text) and
  `<data dir>/metrics/skill-stats.json` so `SKILL.md` stays hash-clean in the ledger. Active skills
  sync symlink-safely to `<data dir>/harness-skills/{pi,claude,codex}/<slug>/SKILL.md`, and
  prompt-time recall (`skill_recall`) injects data-fenced matches with zero LLM calls.
- **`session_stats`, `tool_calls`, pending queue, and code-enforced rejections**
  (`src/core/memory_index.odin`, `src/core/tool_calls.odin`,
  `src/core/pending_proposals.odin`, `src/core/rejections.odin`): the background indexer (schema v12)
  records per-session counters (zero prompt/output text) into `session_stats` and per-tool-call
  telemetry into `tool_calls` (with deterministic positive 63-bit path-hash `source_id` joining
  `sources.source_id`, and repeated strings interned in `tool_strings`; no error sample lines are
  stored—evidence is located by `source_id` and `turn_idx`, and excerpts are read from transcripts
  on disk later) inside rebuildable `<data dir>/memory-index.db`.
  - **Coverage & read-time deduplication:** indexes top-level `pi` and `Claude Code` transcripts
    plus nested `pi` subagent runs
    (`<pi_agent_dir>/sessions/<encoded-cwd>/<parent-stem>/<run-id>/run-N/session.jsonl`, linked via
    `parent_session_id` and `subagent_run`). Subagent discovery runs after all top-level harnesses
    under its own visit budget (per-folder cap equal to its total budget, skipping >62d run folders
    by mtime before descending) so an oversized subagent tree can never disable top-level deletions
    or starve other harnesses; subagent rows are removed only when `lstat` fails or the run has aged
    out, never because a walk was truncated. Subagent runs skip FTS chunking and are excluded from
    top-level views (`memory_sessions`, `memory_search`, and status `docs` counts)
    while remaining readable on demand via `memory_read_session`.

## 7. Delivery

**Decided (2026-11-01, overrides draft 2):** job results are **not** pushed into Atlas's
context; Atlas would only bloat its context with them. A run reaches the user through the Jobs
tab, a macOS notification and the `job.finished` event, which Deckhand's notification centre (the
bell in the top bar) consumes. Atlas reads job state on demand, when the user asks, through the
read-only `job_list` / `job_runs` commands (any caller; results redacted).

When a run ends, the scheduler writes its record, then delivers it in one place
(`jobs_deliver`, `src/core/jobs.odin`). `notify`: `always`; `attention` (`needs_you`, failures and
safety stops, `folder_missing`, a changed no-agent check); `never`. `quiet`, `unchanged` and
skipped runs are never pushed, only listed.

**The report** is the run's `## Summary` and `## Needs you` sections, taken from the final
answer; if they are missing, the last message is used and the run is flagged "no summary".

**Failure alerts.** One alert per distinct error (status + normalised first error line), then a
6 h cooldown for the same error; a separate nudge when the third failure in a row auto-pauses the
job. If a run fails on a network error within 2 minutes of wake, it is retried once before
counting as a failure. (Step 1 has the nudge; the dedupe, cooldown and wake retry are step 6.)

Delivery:
1. **Event** `job.finished` (PROTOCOL.md §3), always emitted: `job`, `title`, `status`,
   `headline` (the one-line summary), `run`, `run_dir`, `summary_path`, `scheduled_at`,
   `needs_you[]`, `unread`. The bell consumes it; a later sink can run a user command with it on
   stdin (the Slack/phone hook point).
2. **Unread markers per run**, rolled up as a count on the Jobs tab (and a dot on its segment).
   A run is read once its report is opened (Last report) or `job_mark_read` is called.
3. **The bell** (notify.odin): every run with `notify` other than `never` goes to
   `notify_job_finished` (job id, title, status finished/needs_you/failed, the one-line summary,
   the run folder). The bell sends the macOS notification and sound for runs that need the user
   or failed, as the Jobs row of *Notify me about* (Settings › Notifications) says (default: a notification while
   Deckhand is in the background, no sound; PROTOCOL.md `set_notifications`), paced by its own
   rules, also when the bell does not collect jobs.
4. **Deckhand's own macOS notification** only for what the bell does not notify: a finished run
   with `notify: always` (at most one per 5 s) and the auto-pause nudge, while Deckhand is in the
   background; none while the Jobs row's macOS notification is never. One run, one OS
   notification.
5. **On demand for Atlas:** `job_list {unread?}` and `job_runs {job, limit?}`: anyone may call
   them, a pi tab's bridge too, so a desk tool can fetch them when the user asks. No notice is
   sent to Atlas's terminal.

macOS notifications come from the window while one is open, else from the core itself (as
"Deckhand Core", `src/coremain/serve.odin`).

Optional (setting, off unless set): after N delivered runs of a job in a row go unread, its row
suggests pausing it.

**Jobs tab** (**Decided**: left column, next to Sessions and Files: Sessions | Files | Jobs,
icons when the column is too narrow for the labels). Rows: name,
project (or global), status dot, next run, last result, unread dot, warnings (runs more
often than 30 min, pending memory changes, blocked actions). A row expands to its last runs,
skipped ticks included with their reason, and what needs the user. Row buttons: Run now, Stop,
Edit, Open note, Last report, Mark read; its "…" (and a right click): Run now / Stop, Pause /
Resume, Enable / Disable, Edit,
Open note, Open last report, Open run folder, Mark read, Delete (confirmed; the note goes to the
Trash, the history stays). Header: New job, Pause all / Resume all, Limits, unread count. New
heartbeat and New memory curation come with steps 5 and 3.

### 7.1 Other machines (decided 2026-11-08, design background-core.md §8.6; M6-F)

Every machine's core runs its own jobs and its own Atlas; the window shows them all. **The local
Atlas is the hub:** it sees the other machines' projects, sessions and jobs in `get_state` (under
each machine's name; desk_state fences each machine's part as data) and acts on their ids as
`control` there (`on_behalf`, PROTOCOL.md §5a "Working on another machine"): that machine applies
`control`'s rules again, so user-only settings and every `machine_*` command stay refused, and a
command it wants confirmed is refused here, not asked. Only this machine's own Atlas and user go
through: a machine viewing this one never reaches a third through it, and **remote Atlases stay
on their machine** (a remote core can send this one nothing but answers). There is no
Atlas-to-Atlas channel. That gate is about direct forwarding only: a machine this one lets connect
(*Allow other machines to connect*) acts as the user here, so it can prompt this Atlas, and through
it, or a shell here, reach the machines this one reaches. It can't change the settings that bound
it and the agents here (`User_Here`: *Allow other machines to connect*, Machines over SSH, the pi
extensions, Claude's and Codex's default flags); only the user at this machine does. Let only
machines you trust as yourself connect.

**Their jobs and bells reach the user here**, because a remote core can't notify: this core
rings for a job there that needs the user (once per run) and for each new entry of that machine's
bell, naming the machine, at most 4 a minute per machine (PROTOCOL.md §5a "Other machines' jobs
and bells"). The Jobs tab lists their jobs read-only after this Mac's (which then sit under this
Mac's own name): under each machine's name, then its owner there (project, Atlas, Chats, Other,
as that machine groups them: `owner` and `owner_name` in `machine_jobs`, display text only), with
what each is up to and the first thing it needs you for. Everything that comes from another
machine is untrusted: one line, no control, bidi or invisible characters, bounded, capped.

## 8. Migration: ATLAS.md

Today: `<data dir>/atlas/ATLAS.md`. New: `<atlas folder>/ATLAS.md` (`<home_dir>/atlas/`). At Atlas's start:
1. Notes copy exists → use it.
2. Else data-dir copy exists → copy it to the notes folder with exclusive create (never
   overwrite), add frontmatter (`type: atlas`), use the copy; the data-dir file stays as fallback.
3. Neither → write the starter into the notes folder.
4. No main folder, or the atlas folder unreachable → use the data-dir copy (or its starter) and
   show a one-line warning in the drawer.

Settings › Atlas & jobs and "Atlas: edit prompt" open whichever copy is in use. The starter
(`ATLAS_PROMPT_STARTER`, `src/core/agent.odin`) names those two places. At each start a file
that is byte for byte an older starter (`ATLAS_PROMPT_OLD_STARTERS`) becomes the current one,
the old kept as `ATLAS.md.bak-<date>`; an edited file is left alone (`agent_prompt_migrate`).

## 9. Build plan

Each step is its own PR with the repo's tests green. Steps 1, 3, 4 and 6 carry the most risk
(unattended execution, permissions, memory integrity).

**Step 1 — Scheduler, job notes, Jobs tab, Run now** (built). The note parser,
cron/every/at/manual, `hours`, wall-clock deadlines, the grace window and skip reasons,
`read`/`full` access, the run lock, limits, safety stops, auto-pause, JSON-mode runs with
preamble and environment, run folders, report extraction, the `## Recent runs` writer,
`folder_missing`, `job.finished`, the Jobs tab with unread markers, the job commands, the main
folder and §8. Tests: `src/core/jobs_test.odin`, `src/jobs_*_test.odin`, and the scene
`tests/scripts/jobs.sh` with a fake `pi` (setting `pi_path`).

**Step 1 as built** (where it differs from or adds to the design):
- **Commands** beyond §3.6's list: `job_delete {job, confirm?}` (the note to the Trash),
  `job_open {job, what: note|report|run_folder}`, `job_stop {job?}`, `jobs_pause` /
  `jobs_resume` with an optional `job` (one job, or all), `job_set_enabled`, the job sheet's
  `job_sheet` and `job_save`, `set_home_dir`, `set_pi_path`, `set_job_limits`. `jobs_resume`,
  `job_set_enabled`, the sheet's and the settings are the user's only. A `read` run has no Deckhand socket or token; a full run's own connection is refused every job command and writes in `jobs/` (§3.6, §3.7), so jobs cannot create jobs.
- **Not yet:** `access: workspace` and `worktree: true` are refused on the job's row (step 4);
  the heartbeat templates (step 5). `## Script` (once `## Check`) runs (§3.3). The heartbeat's
  `HEARTBEAT_OK` → `quiet` is built.
- **Environment:** runs also get `PI_CODING_AGENT_DIR` when it is set. pi is found on the jobs'
  `PATH` in absolute entries only.
- **The prompt** goes after `--`. pi still reads a leading `@…` there as a file to attach, so a
  prompt starting with `@` gets a leading newline.
- **`access: read`** also passes `--tools read,grep,find,ls --exclude-tools 'mcp__*' --no-mcp`
  (`PI_READONLY_ARGS`, `src/core/commands.odin`): pi's `--tools` allowlist covers extension tools
  too, `mcp__*` tools need the exclude, pi's own MCP needs `--no-mcp`. Extensions' own code (hooks)
  still runs. It needs pi 1.0.4 or newer; an older pi fails the run with that reason.
- **Statuses:** over `timeout` → `timeout`; over cost or turns → `over_limit`. Skips of one reason
  in a row are one run line with a count (`⏭ skipped (asleep) ×3`).
- **Who may run what.** `job_run_now` from anyone but the user refuses a paused or disabled job.
  The limits hold for the user too. Limits in the Jobs tab step through presets; the safety stops
  have presets but no "off".
- **Stopping a run** signals pi's whole process tree (children by `proc_listchildpids` on macOS,
  `/proc/<pid>/task/<pid>/children` on Linux, then each one's process group): SIGTERM, then SIGKILL 5 s later. A stopped run's remembered tree gets
  SIGKILL when the run ends, so no child outlives it. Quit and handover: §5.
- **Ticks without frames.** A timer thread in the core posts a scheduler tick every second while a
  run goes (else every 30 s), so due checks and the watchdog never depend on the window.
- **Disk.** `sessions/` is pruned like `runs/`; `events.jsonl` moves to `events.jsonl.1` at 5 MB.
- **The note is the user's.** `## Recent runs` keeps the note's CRLF. The writer renames its temp
  file over the note only if the note did not change since it was read.
- **Test mode** never reads the login shell's `PATH`; the main folder is set explicitly
  (`set_home_dir`), and the `PI_KIT_NOTES_DIR` migration (`notes_env_migrate`) runs only when a
  scene asks for the first-run sheet (`DECKHAND_FIRST_RUN=1`).

**Step 2 — Jobs while the window is closed.** Done by the core (§5); the helper design was
dropped. Left: starting at login (ROADMAP M5) and the power assertion and full-wake check.

**Step 3 — Memory extension (pi-kit).** The four tools, batch ops, caps, lock, provenance, source
tags, scans, `.history`, `changes.log`, the 25% guard, `FORGOTTEN.md`, job queueing, the
`pi-kit memory` CLI, the prompt snapshot, the miss log. Acceptance (pi-kit tests): paths outside
the root refused; a batch over the cap refused as a whole; concurrent updates both land; a job's
update queues; secret, invisible-Unicode and instruction text refused; backup before rewrite; a
curation dropping >25% refused.

**Step 4 — `workspace` access, protected paths, worktree, exact-action approval.**
`PI_KIT_WRITE_ROOTS`, protected paths at every level, `worktree: true`, `PI_KIT_ALLOW_FILE`,
Approve once / Always / Revoke. Acceptance: writes outside the roots and to each protected path
refused at `full`; a worktree run leaves the checkout's dirty files alone; Approve once runs
exactly the stored command (a changed hash is refused); a revoked action is blocked again.

**Step 5 — Heartbeat templates and no-agent checks.** The `## Script` stage is built (§3.3,
`src/core/jobs_script_test.odin`: the same output twice → pi never started; no prompt → the change
is delivered; a non-zero exit → `check_failed`). Left: the templates.

**Step 6 — Delivery polish.** Failure alert dedupe and cooldown, the wake retry, the unread-nudge
setting, the pending-memory review UI, the Rule of Two note. Acceptance: the same error twice
within 6 h alerts once.

**Phase 2 — srt sandbox** (§4.7), after the steps above are in use.

## 10. Decided after the first draft (2026-11-01)

1. ✅ **Curation applies directly.** The user-created curation job is the one job allowed to edit
   USER/MEMORY directly, relying on `.history`, `changes.log`, the 25% guard and FORGOTTEN.md.
   Every other job's USER/MEMORY changes still queue for approval.
2. ✅ **Safety-stop thresholds:** start with 5 identical tool calls, 10 minutes of silence, 3
   failures in a row; adjustable in settings; revisit after step 1 with real jobs (long builds can
   be silent longer).

3. ✅ **No job approvals** (2026-11-01). Any job note runs on its schedule; agents may create and
   edit jobs freely. The controls are the per-job enable toggle, pause and Pause all, and the
   limits and safety stops. Step 1 first shipped HMAC approvals with a Keychain key; macOS asked
   for Keychain access after every rebuild, which cost more than it protected, so they were
   removed. What this gives up: anything running as the user (an interactive agent, a
   full-access job run despite its preamble) can write a job note that then runs on its
   schedule.

## 11. Prior art

What we took from whom (research of 2026-11-01; details may have moved since).

| Source | Taken |
|---|---|
| OpenClaw: [cron](https://docs.openclaw.ai/automation/cron-jobs/how-it-works), [memory](https://docs.openclaw.ai/concepts/memory), [dreaming](https://docs.openclaw.ai/concepts/dreaming), [exec approvals](https://docs.openclaw.ai/tools/exec-approvals), [duplicate delivery](https://github.com/openclaw/openclaw/issues/15692) | heartbeat + `HEARTBEAT.md` + silent OK token; USER/MEMORY + daily notes; nightly curation; approve the exact command; per-job run lock |
| Hermes Agent: [cron](https://hermes-agent.nousresearch.com/docs/user-guide/features/cron), [memory](https://hermes-agent.nousresearch.com/docs/user-guide/features/memory), [delivery bug](https://github.com/NousResearch/hermes-agent/issues/58075) | bounded USER/MEMORY injected at start; no-agent watchdog checks; jobs can't create jobs; delivery from the summary |
| Letta: [sleep-time agents](https://docs.letta.com/guides/agents/architectures/sleeptime), [MemFS](https://docs.letta.com/letta-code/memfs), [benchmark](https://www.letta.com/blog/benchmarking-ai-agent-memory) | curation as a background job; memory as plain files; file search before embeddings |
| [mem0](https://arxiv.org/abs/2504.19413), [Zep](https://arxiv.org/abs/2501.13956) | batch add/update/delete ops; provenance; superseded facts marked, not deleted |
| Claude: [memory tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/memory-tool), [Claude Code memory](https://code.claude.com/docs/en/memory); ChatGPT memory | usage shown to the model; "forget" respected; memory only in private contexts |
| [LongMemEval](https://arxiv.org/abs/2410.10813) | search with time filters and multiple terms |
| [MINJA](https://arxiv.org/abs/2503.03704) | memory injection through ordinary interactions → write scans, source tags, two-source promotion |
| [Goose](https://github.com/aaif-goose/goose), Agent Zero, n8n | loop detection on repeated tool calls; error alerts and retries |
| Claude Code: [routines](https://code.claude.com/docs/en/routines), [desktop scheduled tasks](https://code.claude.com/docs/en/desktop-scheduled-tasks) | "a scheduled prompt cannot approve risky actions"; scheduled time passed to the run; skip-not-backfill |
| [Codex](https://github.com/openai/codex), [ChatGPT/Codex automations](https://learn.chatgpt.com/docs/automations.md?surface=app), [Gemini scheduled actions](https://support.google.com/gemini/answer/16316416), Grok/Perplexity tasks | one-off `at` jobs; frequency warnings; worktree runs |
| [Cursor automations](https://cursor.com/docs/cloud-agent/automations), [Devin scheduled sessions](https://docs.devin.ai/product-guides/scheduled-sessions), [GitHub Copilot automations](https://docs.github.com/en/copilot/how-tos/use-copilot-agents/cloud-agent/create-automations) | isolation for unattended edits; a spending limit doesn't kill a run in progress |
| [The lethal trifecta](https://simonwillison.net/2025/Jun/16/the-lethal-trifecta/), Meta's Agents Rule of Two | the `touches` note (informational only) |
| [sandbox-runtime](https://github.com/anthropic-experimental/sandbox-runtime), [Claude Code sandboxing](https://code.claude.com/docs/en/sandboxing) | phase 2 boundary and its known gaps |
| Apple: [launchd scheduled jobs](https://developer.apple.com/library/archive/documentation/MacOSX/Conceptual/BPSystemStartup/Chapters/ScheduledJobs.html), [SMAppService](https://developer.apple.com/documentation/servicemanagement/smappservice) | login item and approval state; `KeepAlive`; `StartCalendarInterval` coalescing |
