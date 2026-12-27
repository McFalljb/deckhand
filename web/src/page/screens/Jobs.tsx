// Jobs: each with what its last run came to, create job, set limits, and one of them looked into:
// run, stop, pause, open file/report, run history, change owner, trash job, and its report.

import { useEffect, useState } from "preact/hooks";
import type { JobOwner, JobRow, JobSetLimits, ProjectId, RunId, RunRow, RunStatus } from "../../net/protocol.ts";
import { Badge, Button, Card, Chip, Empty, FIELD, Row, Section, type Tone } from "../../ui/kit.tsx";
import { useHost, usePage, useShown, useUi, useViews } from "../app/context.ts";
import { Markdown } from "../doc/Markdown.tsx";
import { goesBy } from "../store/page.ts";
import { jobsHere, machineIn, machineName, projects, spaceName } from "../store/select.ts";
import { useMayEver } from "../use.ts";
import { ago, May, Press, Read } from "./look.tsx";
import { useUnsent } from "./unsent.ts";

type Says = readonly [string, Tone] | null;
const ENDS: { readonly [S in RunStatus]: Says } = {
  running: null, ok: null, quiet: null, unchanged: null, needs_you: null, stopped: ["Stopped", "plain"], stopped_by_pause: ["Stopped", "plain"], stopped_by_quit: ["Stopped", "plain"], stopped_by_update: ["Stopped", "plain"],
  failed: ["Failed", "danger"], over_limit: ["Over its limit", "danger"], timeout: ["Took too long", "danger"], looping: ["Went in circles", "danger"], stalled: ["Got stuck", "danger"],
  folder_missing: ["Folder missing", "danger"], check_failed: ["Check failed", "danger"], unknown: ["Nobody knows how it ended", "danger"],
};
const waits = ({ last }: JobRow): boolean => !!last?.needs_you?.length && !last.handled;
function saysOf(row: JobRow): Says {
  if (row.broken) return ["Broken", "danger"];
  if (waits(row)) return ["Needs you", "warning"];
  if (row.current) return ["Running", "info"];
  if (row.queued) return ["Queued", "info"];
  const ended = row.last && ENDS[row.last.status];
  if (ended) return ended;
  if (row.paused) return ["Paused", "plain"];
  if (!row.enabled) return ["Off", "plain"];
  return row.unread ? [`${row.unread} new`, "success"] : null;
}
const endOf = (last: RunRow | undefined) => last?.ended ?? last?.started;

export function Jobs() {
  const job = useUi((it) => it.job), isKnown = useViews((views) => !!views.jobs), row = useViews((views) => jobsHere(views).find((it) => it.job === job));
  if (!isKnown) return <Empty>Nothing is known of the jobs yet.</Empty>;
  if (!job) return <All />;
  return row ? <Job key={job} row={row} /> : <Empty>This job isn't listed any more.</Empty>;
}

function All() {
  const page = usePage();
  const host = useHost();
  const { jobs, broken, paused, no_folder, limit_reached, limits } = useViews((views) => views.jobs!);
  const here = useViews(jobsHere);
  const elsewhere = jobs.filter((it) => !here.includes(it));
  const epoch = useShown((it) => it.welcome?.store_epoch);
  const [creating, setCreating] = useState(false);
  const [editingLimits, setEditingLimits] = useState(false);

  useEffect(() => {
    setCreating(false);
    setEditingLimits(false);
  }, [epoch]);

  const all = { which: { all: true } } as const;
  const pauses = paused
    ? <Press key="resume" command="job.resume" does={() => page.run("job.resume", all)}>Resume all</Press>
    : <Press key="pause" command="job.pause" does={() => page.run("job.pause", all)}>Pause all</Press>;

  return (
    <div class="flex flex-col gap-5 p-2">
      {limit_reached ? <Empty>The spending limit is reached. No job starts until it resets.</Empty> : null}
      <Section
        title="Jobs"
        count={here.length}
        end={
          <div class="flex flex-wrap gap-1">
            {!no_folder ? (
              <May command="job.create">
                <Button icon="plus" onClick={() => setCreating((v) => !v)}>
                  {creating ? "Cancel job" : "New job"}
                </Button>
              </May>
            ) : null}
            <May command="job.set_limits">
              <Button onClick={() => setEditingLimits((v) => !v)}>
                {editingLimits ? "Close limits" : "Limits"}
              </Button>
            </May>
            {here.length ? pauses : null}
          </div>
        }
      >
        {creating && !no_folder ? <CreateJobForm onDone={() => setCreating(false)} /> : null}
        {editingLimits ? <LimitsForm key={JSON.stringify(limits)} limits={limits} onDone={() => setEditingLimits(false)} /> : null}
        {here.length || broken.length ? null : <Empty>{no_folder ? `No folder for jobs is chosen yet: do that on ${host}.` : `No jobs yet. Ask Atlas for one, or make one in Deckhand on ${host}.`}</Empty>}
        {here.map((it) => <Line key={it.job} row={it} goes={() => page.toPage("jobs", null, it.job)} />)}
      </Section>
      {elsewhere.length ? <Section title="On other machines">{elsewhere.map((it) => <Line key={it.job} row={it} />)}</Section> : null}
      {broken.length ? <Section title="Can't be read">{broken.map((it) => <div key={it.note} class="px-3 py-1"><p class="break-words text-md">{it.name}</p><p class="break-words text-sm text-danger">{it.why}</p></div>)}</Section> : null}
    </div>
  );
}

function CreateJobForm({ onDone }: { onDone: () => void }) {
  const page = usePage();
  const mayCreate = useMayEver(page.core, "job.create");
  const localProjects = useViews((views) => projects(views).filter((it) => machineIn(it.project) === null && !it.missing));
  const [name, setName] = useState("");
  const [schedule, setSchedule] = useState("");
  const [prompt, setPrompt] = useState("");
  const [ownerKey, setOwnerKey] = useState<string>("default");
  const [busy, setBusy] = useState(false);

  const isDirty = name.trim().length > 0 || schedule.trim().length > 0 || prompt.trim().length > 0;
  useUnsent(page.core, isDirty, () => {
    setName("");
    setSchedule("");
    setPrompt("");
    setOwnerKey("default");
    onDone();
  });

  const ownerOf = (): JobOwner | undefined => {
    if (ownerKey === "default") return undefined;
    if (ownerKey === "atlas") return { kind: "atlas" };
    if (ownerKey === "chats") return { kind: "chats" };
    if (ownerKey === "nobody") return { kind: "nobody" };
    return { kind: "project", project: ownerKey as ProjectId };
  };

  const submit = async (event: Event) => {
    event.preventDefault();
    if (!mayCreate || busy) return;
    setBusy(true);
    try {
      const owner = ownerOf();
      const ended = await page.run("job.create", {
        ...(name.trim() ? { name: name.trim() } : {}),
        ...(schedule.trim() ? { schedule: schedule.trim() } : {}),
        ...(prompt.trim() ? { prompt: prompt.trim() } : {}),
        ...(owner ? { owner } : {}),
      });
      if (ended.end === "ok") {
        setName("");
        setSchedule("");
        setPrompt("");
        onDone();
        page.says(`Created job ${ended.reply.job}.`);
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card class="mx-1 mb-2">
      <form class="flex flex-col gap-2" onSubmit={(e) => void submit(e)}>
        <input class={FIELD} type="text" aria-label="Job name" placeholder="Job name" value={name} readOnly={busy} onInput={(e) => setName(e.currentTarget.value)} />
        <input class={FIELD} type="text" aria-label="Job schedule" placeholder="Schedule (e.g. 0 9 * * *)" value={schedule} readOnly={busy} onInput={(e) => setSchedule(e.currentTarget.value)} />
        <textarea class={FIELD} rows={3} aria-label="Job prompt" placeholder="What should this job do?" value={prompt} readOnly={busy} onInput={(e) => setPrompt(e.currentTarget.value)} />
        <div class="flex flex-wrap gap-2" role="group" aria-label="New job owner">
          <Chip on={ownerKey === "default"} onClick={() => setOwnerKey("default")}>By folder</Chip>
          <Chip on={ownerKey === "atlas"} onClick={() => setOwnerKey("atlas")}>Atlas</Chip>
          <Chip on={ownerKey === "chats"} onClick={() => setOwnerKey("chats")}>Chats</Chip>
          {localProjects.map((p) => (
            <Chip key={p.project} on={ownerKey === p.project} onClick={() => setOwnerKey(p.project)}>{p.name}</Chip>
          ))}
        </div>
        <May command="job.create">
          <div class="flex flex-wrap gap-2">
            <Button type="submit" intent="primary" isBusy={busy}>Create job</Button>
          </div>
        </May>
      </form>
    </Card>
  );
}

const LIMIT_FIELDS: readonly (readonly [keyof JobSetLimits, string, "float" | "int", number])[] = [
  ["run_usd", "Per-run USD limit", "float", 0],
  ["day_usd", "Daily USD limit", "float", 0],
  ["week_usd", "Weekly USD limit", "float", 0],
  ["month_usd", "Monthly USD limit", "float", 0],
  ["run_seconds", "Max run seconds", "int", 0],
  ["run_turns", "Max run turns", "int", 0],
  ["at_once", "Max concurrent jobs", "int", 0],
  ["same_call", "Max repeated tool calls", "int", 1],
  ["silent_seconds", "Max silent seconds", "int", 1],
  ["failures", "Max consecutive failures", "int", 1],
];

function LimitsForm({ limits, onDone }: { limits: JobSetLimits; onDone: () => void }) {
  const page = usePage();
  const initial = () => Object.fromEntries(LIMIT_FIELDS.map(([key]) => [key, limits[key] !== undefined ? String(limits[key]) : ""]));
  const [values, setValues] = useState<Record<string, string>>(initial);
  const [busy, setBusy] = useState(false);

  const isDirty = LIMIT_FIELDS.some(([key]) => values[key] !== (limits[key] !== undefined ? String(limits[key]) : ""));
  useUnsent(page.core, isDirty, () => {
    setValues(initial());
    onDone();
  });

  const submit = async (event: Event) => {
    event.preventDefault();
    if (busy) return;
    const args: Record<string, number> = {};
    for (const [key, label, kind, min] of LIMIT_FIELDS) {
      const raw = values[key]?.trim() ?? "";
      if (!raw) continue;
      const n = Number(raw);
      if (!Number.isFinite(n) || n < min || (kind === "int" && !Number.isInteger(n))) {
        page.says(`${label} must be a valid number${min > 0 ? ` (at least ${min})` : ""}.`, true);
        return;
      }
      args[key] = n;
    }
    setBusy(true);
    try {
      const ended = await page.run("job.set_limits", args as JobSetLimits);
      if (ended.end === "ok") {
        page.says("Saved job limits.");
        onDone();
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <May command="job.set_limits">
      <Card class="mx-1 mb-2">
        <form class="flex flex-col gap-2" onSubmit={(e) => void submit(e)}>
          <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
            {LIMIT_FIELDS.map(([key, label, kind, min]) => (
              <label key={key} class="flex flex-col gap-1 text-sm text-secondary">
                <span>{label}</span>
                <input
                  class={FIELD}
                  type="number"
                  step={kind === "float" ? "any" : "1"}
                  min={min}
                  inputMode={kind === "float" ? "decimal" : "numeric"}
                  aria-label={label}
                  value={values[key] ?? ""}
                  readOnly={busy}
                  onInput={(e) => setValues((prev) => ({ ...prev, [key]: e.currentTarget.value }))}
                />
              </label>
            ))}
          </div>
          <div class="flex flex-wrap gap-2">
            <Button type="submit" intent="primary" isBusy={busy}>Save limits</Button>
          </div>
        </form>
      </Card>
    </May>
  );
}

function Line({ row, goes }: { row: JobRow; goes?: () => void }) {
  const says = saysOf(row), machine = useViews((views) => machineName(views, row.job)), needs = goes || !waits(row) ? "" : row.last!.needs_you!.join(" · ");
  return <Row title={row.name} sub={[machine, needs || row.last?.headline || row.schedule_words].filter(Boolean).join(" · ")} end={says ? <Badge tone={says[1]}>{says[0]}</Badge> : <span class="text-sm text-muted">{ago(endOf(row.last))}</span>} onClick={goes} />;
}

const ownerIdentity = (owner: JobOwner | undefined): string => (!owner ? "default" : owner.kind === "project" ? owner.project : owner.kind);

/** What each button does is said with the run and job identity that the user saw. */
function Job({ row }: { row: JobRow }) {
  const page = usePage();
  const { job, last, current, note } = row;
  const says = saysOf(row);
  const which = { job };
  const owner = useViews((views) => row.owner_name ?? (row.project && spaceName(views, row.project)));
  const localProjects = useViews((views) => projects(views).filter((it) => machineIn(it.project) === null && !it.missing));
  const epoch = useShown((it) => it.welcome?.store_epoch);
  const linkNo = useShown((it) => it.link.no);
  const next = row.next && row.enabled && !row.paused ? `next ${new Date(row.next).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short", hour: "numeric", minute: "2-digit" })}` : "";

  const [showRuns, setShowRuns] = useState(false);
  const [pickedRun, setPickedRun] = useState<RunId | null>(null);
  const [changingOwner, setChangingOwner] = useState(false);
  const [confirmTrash, setConfirmTrash] = useState(false);
  const maySetOwner = useMayEver(page.core, "job.set_owner");

  // Reset destructive confirmation if job identity/name, link, or store changes.
  useEffect(() => setConfirmTrash(false), [job, row.name, epoch, linkNo]);
  useEffect(() => {
    setShowRuns(false);
    setPickedRun(null);
    setChangingOwner(false);
  }, [job, epoch]);

  const openPart = async (what: "note" | "report") => {
    const still = page.stillHere();
    const ended = await page.run("job.open", { job, what });
    if (ended.end !== "ok" || !still()) return;
    const { tab } = ended.reply;
    const tabRow = tab ? page.core.shown.getState().views.tabs?.[tab] : undefined;
    if (tab && tabRow && page.core.can(goesBy(tab))) page.toSession(tabRow.session, tab);
    else page.says(what === "note" ? "Opened job file." : "Opened report.");
  };

  const setOwner = async (nextOwner?: JobOwner) => {
    const ended = await page.run("job.set_owner", { job, ...(nextOwner ? { owner: nextOwner } : {}) });
    if (ended.end === "ok") {
      setChangingOwner(false);
      page.says("Updated job owner.");
    }
  };

  const trashJob = async () => {
    const still = page.stillHere();
    const ended = await page.run("job.trash", { job }, { link: linkNo });
    setConfirmTrash(false);
    if (ended.end === "ok") {
      page.says(`Moved ${row.name} to trash.`);
      if (still()) page.toPage("jobs");
    }
  };

  const currentOwnerKey = ownerIdentity(row.owner);
  const shownRun = pickedRun ?? last?.run;

  return (
    <div class="flex flex-col gap-5 p-2">
      <div class="flex flex-col gap-1 px-3">
        <h1 class="flex items-center gap-2 text-xl font-semibold"><span class="truncate">{row.name}</span>{says ? <Badge tone={says[1]}>{says[0]}</Badge> : null}</h1>
        <p class="break-words text-sm text-muted">{[row.schedule_words, next, owner, note?.model].filter(Boolean).join(" · ")}</p>
      </div>
      <div class="flex flex-wrap gap-2 px-3">
        {current
          ? <Press key={current.run} command="job.stop" intent="danger" icon="stop" does={() => page.run("job.stop", { which })}>Stop</Press>
          : <Press key="run" command="job.run" intent="primary" icon="play" disabled={row.queued || !!row.broken} does={() => page.run("job.run", { job })}>Run now</Press>}
        {row.paused ? <Press key="resume" command="job.resume" does={() => page.run("job.resume", { which })}>Resume</Press> : <Press key="pause" command="job.pause" does={() => page.run("job.pause", { which })}>Pause</Press>}
        <Press key={`is ${row.enabled}`} command="job.set_enabled" does={() => page.run("job.set_enabled", { job, on: !row.enabled })}>{row.enabled ? "Turn off" : "Turn on"}</Press>
        {last ? <Press key={`after ${last.run}`} command="job.follow_up" does={() => page.run("job.follow_up", { job, run: last.run })}>Ask Atlas to follow up</Press> : null}
        {last && row.unread ? <Press key={`read ${last.run}`} command="job.mark_read" does={() => page.run("job.mark_read", { which })}>Mark as read</Press> : null}
        <Press key={`open:note:${job}`} command="job.open" icon="file" does={() => openPart("note")}>Open job file</Press>
        {last ? <Press key={`open:report:${job}:${last.run}`} command="job.open" does={() => openPart("report")}>Open report</Press> : null}
        <May command="job.runs">
          <Button onClick={() => setShowRuns((v) => !v)}>{showRuns ? "Hide run history" : "Run history"}</Button>
        </May>
        <May command="job.set_owner">
          <Button onClick={() => setChangingOwner((v) => !v)}>{changingOwner ? "Cancel owner" : "Change owner"}</Button>
        </May>
        <May command="job.trash">
          {confirmTrash ? (
            <>
              <Button onClick={() => setConfirmTrash(false)}>Keep job</Button>
              <Press key={`trash:${job}:${row.name}`} command="job.trash" intent="danger" does={trashJob}>Confirm trash</Press>
            </>
          ) : (
            <Button intent="danger" onClick={() => setConfirmTrash(true)}>Trash job…</Button>
          )}
        </May>
      </div>

      {changingOwner ? (
        <Card key={`owner:${job}:${currentOwnerKey}`} class="mx-1">
          <p class="text-sm font-semibold text-secondary">Choose job owner</p>
          <div class="flex flex-wrap gap-2" role="group" aria-label="Job owner">
            <Press key={`owner:${job}:default`} command="job.set_owner" does={() => setOwner(undefined)}>By folder</Press>
            <Press key={`owner:${job}:atlas`} command="job.set_owner" does={() => setOwner({ kind: "atlas" })}>Atlas</Press>
            <Press key={`owner:${job}:chats`} command="job.set_owner" does={() => setOwner({ kind: "chats" })}>Chats</Press>
            <Press key={`owner:${job}:nobody`} command="job.set_owner" does={() => setOwner({ kind: "nobody" })}>Nobody</Press>
            {localProjects.map((p) => (
              maySetOwner ? (
                <Press key={`owner:${job}:${p.project}`} command="job.set_owner" does={() => setOwner({ kind: "project", project: p.project })}>
                  {p.name}
                </Press>
              ) : (
                <span key={p.project} class="px-2 text-sm text-muted">{p.name}</span>
              )
            ))}
          </div>
        </Card>
      ) : null}

      {[row.broken, row.paused_why, ...(row.warnings ?? [])].filter(Boolean).map((it) => <p key={it} class="break-words px-3 text-md text-warning">{it}</p>)}

      {last && waits(row) ? (
        <Card class="mx-1">
          <h2 class="text-sm font-semibold text-warning">Needs you</h2>
          {last.needs_you!.map((it, n) => <p key={n} class="break-words text-md">{it}</p>)}
          <div class="flex"><Press key={last.run} command="job.mark_read" does={() => page.run("job.mark_read", { which, run: last.run, handled: true })}>Mark as handled</Press></div>
        </Card>
      ) : null}

      {current ? (
        <Section title="Running now">
          {current.progress ? <p class="break-words px-3 text-md">{current.progress}</p> : null}
          {current.output ? <pre class="mx-1 max-h-72 overflow-auto whitespace-pre-wrap break-words rounded-md bg-subtle p-2 font-mono text-code">{current.output}</pre> : null}
        </Section>
      ) : null}

      {showRuns ? (
        <May command="job.runs">
          <Section title="Run history">
            <Read command="job.runs" args={{ job, limit: 20 }} since={last?.run}>
              {({ runs }) => (
                runs.length ? (
                  <div class="flex flex-col">
                    {runs.map((run) => {
                      const statusBadge = ENDS[run.status];
                      const meta = [
                        ago(endOf(run)),
                        run.turns !== undefined ? `${run.turns} turns` : "",
                        run.cost_usd !== undefined ? `$${run.cost_usd.toFixed(2)}` : "",
                      ].filter(Boolean).join(" · ");
                      return (
                        <Row
                          key={run.run}
                          title={run.headline || run.run}
                          sub={meta}
                          on={shownRun === run.run}
                          end={statusBadge ? <Badge tone={statusBadge[1]}>{statusBadge[0]}</Badge> : <Badge tone="success">{run.status}</Badge>}
                          onClick={() => setPickedRun(run.run)}
                        />
                      );
                    })}
                  </div>
                ) : (
                  <Empty>No runs recorded yet.</Empty>
                )
              )}
            </Read>
          </Section>
        </May>
      ) : null}

      {shownRun ? (
        <May command="job.report">
          <Section title={pickedRun && pickedRun !== last?.run ? `Run ${pickedRun}` : `Last run ${ago(endOf(last))}`}>
            <Read command="job.report" args={{ job, run: shownRun }}>{({ run, text, truncated }) => <div class="px-3"><Markdown src={text || run.headline || "No report."} />{truncated ? <Empty>It goes on: this is only its beginning.</Empty> : null}</div>}</Read>
          </Section>
        </May>
      ) : null}

      {note?.prompt ? <Section title="What it does"><p class="whitespace-pre-wrap break-words px-3 text-md text-secondary">{note.prompt}</p></Section> : null}
    </div>
  );
}
