// The Jobs tab (src/ui_jobs.odin), from state.jobs: the header (unread, New job, Pause all /
// Resume all, Limits), the limits and safety stops (settings.job_limits: preset values and a
// typed one), then the jobs under their owner (a project, Atlas, Chats, Other: jobs.ts), each
// with what it does now, Run now or Stop, and its menu (Edit…: the job sheet, JobSheet.tsx; Run
// history…; Delete…). A click opens a row: its warnings, what needs you and its recent runs.
// Other machines' jobs follow under their machine's name, read-only.

import { useState } from "preact/hooks";
import { menuAt, useApp, type App, type MenuItem } from "./ctx.ts";
import { Icon, StatusMark, type IconName } from "./icons.tsx";
import { IconButton, focusSession } from "./Sidebar.tsx";
import { openJobSheet } from "./JobSheet.tsx";
import type { Mark } from "../status.ts";
import {
  LIMIT_ROWS,
  groupOwnerValue,
  jobGroups,
  jobLine,
  jobRows,
  limitEntryHint,
  limitEntryText,
  limitParse,
  limitText,
  limitValue,
  openedSession,
  tildePath,
  recentLine,
  runBlocked,
  type JobGroup,
  type JobRow as Job,
  type LimitRow,
  type OwnerKind,
} from "./jobs.ts";

function jobMark(j: Job): Mark {
  if (j.err) return "error";
  if (j.running) return "working";
  if (j.paused || j.needs_you.length) return "waiting";
  if (j.last_status === "ok" || j.last_status === "quiet" || j.last_status === "finished") return "done";
  if (j.last_status && j.last_status !== "needs_you" && j.last_status !== "unchanged") return "error";
  return "idle";
}

const OWNER_ICON: Record<OwnerKind, IconName> = { project: "folder", atlas: "compose", chats: "chat", other: "clock" };

// The page's own view of the tab (not saved, never the Mac's): the folded groups and machines,
// the open row, whether the limits show.
const folded = new Set<string>();
const view = { open: "", limits: false };

export function JobsPanel() {
  const app = useApp();
  const { store } = app;
  const [, redraw] = useState(0);
  const again = () => redraw((n) => n + 1);
  const jobs = jobRows(store.jobs);
  const others = jobRows(store.machineJobs);
  const paused = !!store.settings.jobs_paused;
  const unread = store.jobsUnread;
  const multi = !!store.settings.remote_machines && store.machines.length > 0;
  const fold = (key: string) => {
    if (!folded.delete(key)) folded.add(key);
    again();
  };
  const now = Date.now() / 1000;
  return (
    <div class="jobs">
      <div class="nav-header">
        <span class="nav-title static">JOBS</span>
        {unread > 0 ? <span class="jobs-unread">{unread} unread</span> : null}
        <span class="spacer" />
        <IconButton small icon="plus" label="New job: a form that writes the job's note" run={() => openJobSheet(app, "")} />
        {paused ? (
          <IconButton small icon="play" label="Resume all jobs" run={() => app.run({ type: "jobs_resume" })} />
        ) : (
          <IconButton small icon="pause" label="Pause all jobs (running ones finish)" run={() => app.run({ type: "jobs_pause" })} />
        )}
        <IconButton
          small
          icon="sliders"
          label="Limits and safety stops"
          on={view.limits}
          run={() => {
            view.limits = !view.limits;
            again();
          }}
        />
      </div>
      {paused ? (
        <div class="jobs-paused" role="status">
          <span class="jobs-paused-text">All jobs paused</span>
          <button type="button" class="btn small" onClick={() => app.run({ type: "jobs_resume" })}>
            Resume all
          </button>
        </div>
      ) : null}
      {view.limits ? <JobLimits /> : null}
      <div class="nav">
        {jobs.length === 0 && others.length === 0 ? (
          <div class="empty-state">
            <div>No jobs yet</div>
            <div class="muted small">New job (+) writes a job note</div>
          </div>
        ) : null}
        {multi && jobs.length ? <MachineHeader k="m:0" name={store.web?.here?.name || "this machine"} note={store.web?.here?.label ?? ""} right={String(jobs.length)} fold={fold} /> : null}
        {multi && folded.has("m:0")
          ? null
          : jobGroups(jobs).map((g) => <Group key={g.key} g={g} all={jobs} now={now} fold={fold} again={again} />)}
        {[...new Set(others.map((j) => j.machine))].map((no) => {
          const mine = others.filter((j) => j.machine === no);
          const m = store.machines.find((x) => x.no === no);
          const live = !m || m.status === "online";
          const key = "m:" + no;
          return (
            <div class={"jobs-machine" + (live ? "" : " away")} key={key}>
              <MachineHeader k={key} name={store.machineName(no)} note="" right={live ? String(mine.length) : (m?.status ?? "").replaceAll("_", " ")} fold={fold} />
              {folded.has(key) ? null : jobGroups(others, no).map((g) => <Group key={g.key} g={g} all={mine} now={now} fold={fold} again={again} remote />)}
            </div>
          );
        })}
      </div>
    </div>
  );
}

// A machine's header: On <name>, a click folds its jobs.
function MachineHeader({ k, name, note, right, fold }: { k: string; name: string; note: string; right: string; fold: (key: string) => void }) {
  const shut = folded.has(k);
  return (
    <button type="button" class="jobs-group machine" aria-expanded={shut ? "false" : "true"} title="Fold or unfold" onClick={() => fold(k)}>
      <Icon name={shut ? "chevron-right" : "chevron-down"} size={12} class="muted" />
      <span class="jobs-group-name">On {name}</span>
      {note ? <span class="jobs-group-note">{note}</span> : null}
      <span class="spacer" />
      <span class="jobs-group-count">{right}</span>
    </button>
  );
}

// An owner's group: its row (folds; "+" is New job for it), then its jobs.
function Group({ g, all, now, fold, again, remote }: { g: JobGroup; all: Job[]; now: number; fold: (key: string) => void; again: () => void; remote?: boolean }) {
  const app = useApp();
  const shut = folded.has(g.key);
  const owner = remote ? "" : groupOwnerValue(g, app.store.projects);
  return (
    <div class="jobs-owner">
      {g.label ? (
        <div class="jobs-group-row">
          <button type="button" class="jobs-group" aria-expanded={shut ? "false" : "true"} title={`${g.label}: ${g.jobs.length} ${g.jobs.length === 1 ? "job" : "jobs"} (click to fold or unfold)`} onClick={() => fold(g.key)}>
            <Icon name={shut ? "chevron-right" : "chevron-down"} size={12} class="muted" />
            <Icon name={OWNER_ICON[g.kind]} size={14} class="muted" />
            <span class="jobs-group-name">{g.label}</span>
            <span class="spacer" />
            {g.unread ? <span class="jobs-unread-dot" title="Unread runs" aria-label="Unread runs" /> : null}
            <span class="jobs-group-count">{g.jobs.length}</span>
          </button>
          {owner ? <IconButton small icon="plus" label={`New job for ${g.label}`} run={() => openJobSheet(app, "", owner)} /> : null}
        </div>
      ) : null}
      {shut && g.label ? null : g.jobs.map((j) => <JobRowView key={j.id} j={j} all={all} now={now} again={again} remote={remote} />)}
    </div>
  );
}

function JobRowView({ j, all, now, again, remote }: { j: Job; all: Job[]; now: number; again: () => void; remote?: boolean }) {
  const app = useApp();
  const open = !remote && view.open === j.id;
  const line = jobLine(j, now);
  const blocked = remote ? "" : runBlocked(j, all, { jobs_paused: !!app.store.settings.jobs_paused, job_limits: app.store.jobLimits });
  const toggle = () => {
    if (remote) return;
    view.open = open ? "" : j.id;
    again();
  };
  return (
    <div
      class={"job-row" + (open ? " open" : "") + (j.enabled || remote ? "" : " off")}
      onContextMenu={(e) => {
        if (remote) return;
        e.preventDefault();
        menuAt(app, e, jobItems(app, j));
      }}
    >
      <div class="job-top">
        <StatusMark mark={jobMark(j)} />
        {remote ? (
          <span class="title">{j.name || j.id}</span>
        ) : (
          <button type="button" class="job-name title" aria-expanded={open ? "true" : "false"} title={`${j.name || j.id} · ${j.schedule}`} onClick={toggle}>
            {j.name || j.id}
          </button>
        )}
        {j.unread ? <span class="badge inline" title="Unread runs">{j.unread}</span> : null}
        <span class="spacer" />
        {remote ? null : (
          <span class="job-more">
            <IconButton small icon="more" label="More actions" run={(e) => menuAt(app, e, jobItems(app, j))} />
          </span>
        )}
        {remote ? null : j.running ? (
          <button type="button" class="btn small" title="Stop this run" onClick={() => app.run({ type: "job_stop", job: j.id })}>
            <Icon name="stop" size={12} /> Stop
          </button>
        ) : (
          <button type="button" class="btn small job-run" disabled={!!blocked} aria-disabled={blocked ? "true" : "false"} title={blocked || "Run it now"} onClick={() => app.run({ type: "job_run_now", job: j.id })}>
            <Icon name="play" size={12} /> Run now
          </button>
        )}
      </div>
      <div class={"job-sub tone-" + line.tone}>{j.needs_you.length && remote ? `Needs you: ${j.needs_you[0]}` : line.text}</div>
      {!remote && !open && blocked && !j.err ? <div class="job-sub job-blocked">{blocked}</div> : null}
      {!remote && !open && j.needs_you.length ? <div class="job-sub waiting-ink">Needs you: {j.needs_you[0]}</div> : null}
      {open ? (
        <div class="job-detail">
          <div class="job-detail-line muted">
            {j.schedule}
            {j.folder ? ` · ${j.folder}` : ""}
          </div>
          {blocked ? <div class="job-detail-line job-blocked">{blocked}</div> : null}
          {j.warnings.map((w) => (
            <div class="job-detail-line waiting-ink">⚠ {w}</div>
          ))}
          {j.needs_you.length ? (
            <>
              <div class="job-detail-head">Needs you</div>
              {j.needs_you.map((n) => (
                <div class="job-detail-line waiting-ink">• {n}</div>
              ))}
            </>
          ) : null}
          {j.opened.length ? (
            <>
              <div class="job-detail-head">
                Opened {j.opened.length} {j.opened.length === 1 ? "session" : "sessions"}
              </div>
              {j.opened.map((l) => {
                const s = openedSession(l, app.store.openSessions, j.id);
                const where = tildePath(l.cwd, app.store.projects);
                return s ? (
                  <button type="button" class="job-detail-line job-opened" title="Show this session (its last run opened it)" onClick={() => focusSession(app, s.id)}>
                    • {where}
                    {s.title ? ` · ${s.title}` : ""}
                  </button>
                ) : (
                  <div class="job-detail-line job-opened muted">• {where} (closed)</div>
                );
              })}
            </>
          ) : null}
          {j.recent.length ? (
            <>
              <div class="job-detail-head">Recent runs</div>
              {j.recent.map((l) => (
                <div class="job-detail-line muted">{recentLine(l)}</div>
              ))}
            </>
          ) : null}
          <div class="job-detail-btns">
            <button type="button" class="btn small" title="Edit the job in a form (or as its note)" onClick={() => openJobSheet(app, j.id)}>
              Edit
            </button>
            <button type="button" class="btn small" title="Every run: status, time, cost and what it said" onClick={() => openJobSheet(app, j.id, "", "history")}>
              Run history
            </button>
            {j.unread > 0 ? (
              <button type="button" class="btn small" title="Mark its runs read" onClick={() => app.run({ type: "job_mark_read", job: j.id })}>
                Mark read
              </button>
            ) : null}
          </div>
        </div>
      ) : null}
    </div>
  );
}

// The limits (off unless set) and the safety stops (never off): each row's value opens its
// preset values and a field for any other.
function JobLimits() {
  const app = useApp();
  const limits = app.store.jobLimits;
  const [open, setOpen] = useState("");
  return (
    <div class="job-limits" role="group" aria-label="Limits and safety stops">
      <div class="job-limits-note">Limits (off unless set) and safety stops</div>
      {LIMIT_ROWS.map((row) => (
        <LimitRowView key={row.key} row={row} value={limitValue(row, limits)} open={open === row.key} toggle={() => setOpen(open === row.key ? "" : row.key)} />
      ))}
    </div>
  );
}

function LimitRowView({ row, value, open, toggle }: { row: LimitRow; value: number; open: boolean; toggle: () => void }) {
  const app = useApp();
  const [text, setText] = useState("");
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const send = async (v: number) => {
    if (busy) return;
    setBusy(true);
    setErr("");
    const r = await app.link.run({ type: "set_job_limits", [row.key]: v });
    setBusy(false);
    if (r.ok) setText("");
    else setErr(r.error === "not connected" ? "Not connected: try again once the page is back" : r.error || "That did not work");
  };
  const custom = () => {
    const p = limitParse(row, text);
    if (!p.ok) return setErr(p.error);
    send(p.value);
  };
  return (
    <div class={"job-limit" + (open ? " open" : "")}>
      <div class="job-limit-row">
        <span class="job-limit-label">{row.label}</span>
        <button type="button" class={"chip job-limit-value" + (open ? " on" : "")} aria-expanded={open ? "true" : "false"} title={row.safety ? "A safety stop: it cannot be turned off" : "Change this limit"} onClick={toggle}>
          {limitText(row, value)}
        </button>
      </div>
      {open ? (
        <div class="job-limit-edit">
          <div class="job-chips" role="radiogroup" aria-label={row.label}>
            {row.steps.map((v) => (
              <button type="button" role="radio" aria-checked={v === value ? "true" : "false"} class={"chip" + (v === value ? " on" : "")} disabled={busy} onClick={() => send(v)}>
                {limitText(row, v)}
              </button>
            ))}
          </div>
          <form
            class="job-limit-custom"
            onSubmit={(e) => {
              e.preventDefault();
              custom();
            }}
          >
            <input
              class="field job-limit-field"
              type="text"
              inputMode="decimal"
              value={text}
              placeholder={limitEntryText(row, value)}
              aria-label={`${row.label}: ${limitEntryHint(row)}`}
              onInput={(e) => {
                setText((e.target as HTMLInputElement).value);
                setErr("");
              }}
            />
            <span class="job-limit-unit">{limitEntryHint(row)}</span>
            <button type="submit" class="btn small" disabled={busy || !text.trim()}>
              Set
            </button>
          </form>
          {err ? (
            <div class="job-limit-err" role="alert">
              {err}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

// A job's menu, as the window's (src/ui_jobs.odin): what it runs now, then Edit…, its runs and Delete….
function jobItems(app: App, j: Job): MenuItem[] {
  const items: MenuItem[] = [];
  if (j.running) items.push({ label: "Stop", run: () => app.run({ type: "job_stop", job: j.id }) });
  else if (!j.err) items.push({ label: "Run now", run: () => app.run({ type: "job_run_now", job: j.id }) });
  items.push(j.paused ? { label: "Resume", run: () => app.run({ type: "jobs_resume", job: j.id }) } : { label: "Pause", run: () => app.run({ type: "jobs_pause", job: j.id }) });
  if (!j.err) items.push({ label: j.enabled ? "Disable" : "Enable", run: () => app.run({ type: "job_set_enabled", job: j.id, on: !j.enabled }) });
  items.push({ sep: true });
  items.push({ label: "Edit…", run: () => openJobSheet(app, j.id) });
  items.push({ label: "Run history…", run: () => openJobSheet(app, j.id, "", "history") });
  if (j.unread > 0) items.push({ label: "Mark read", run: () => app.run({ type: "job_mark_read", job: j.id }) });
  items.push({ sep: true });
  items.push({ label: "Delete…", danger: true, run: () => app.run({ type: "job_delete", job: j.id }) });
  return items;
}
