// Jobs: each with what its last run came to, and one of them looked into: run, stop, pause, and its report.

import type { JobRow, RunRow, RunStatus } from "../../net/protocol.ts";
import { Badge, Card, Empty, Row, Section, type Tone } from "../../ui/kit.tsx";
import { useHost, usePage, useUi, useViews } from "../app/context.ts";
import { Markdown } from "../doc/Markdown.tsx";
import { jobsHere, machineName, spaceName } from "../store/select.ts";
import { ago, May, Press, Read } from "./look.tsx";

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
  const page = usePage(), host = useHost(), { jobs, broken, paused, no_folder, limit_reached } = useViews((views) => views.jobs!), here = useViews(jobsHere), elsewhere = jobs.filter((it) => !here.includes(it));
  const all = { which: { all: true } } as const;
  const pauses = paused ? <Press key="resume" command="job.resume" does={() => page.run("job.resume", all)}>Resume all</Press> : <Press key="pause" command="job.pause" does={() => page.run("job.pause", all)}>Pause all</Press>;
  return (
    <div class="flex flex-col gap-5 p-2">
      {limit_reached ? <Empty>The spending limit is reached. No job starts until it resets.</Empty> : null}
      <Section title="Jobs" count={here.length} end={here.length ? pauses : null}>
        {here.length || broken.length ? null : <Empty>{no_folder ? `No folder for jobs is chosen yet: do that on ${host}.` : `No jobs yet. Ask Atlas for one, or make one in Deckhand on ${host}.`}</Empty>}
        {here.map((it) => <Line key={it.job} row={it} goes={() => page.toPage("jobs", null, it.job)} />)}
      </Section>
      {elsewhere.length ? <Section title="On other machines">{elsewhere.map((it) => <Line key={it.job} row={it} />)}</Section> : null}
      {broken.length ? <Section title="Can't be read">{broken.map((it) => <div key={it.note} class="px-3 py-1"><p class="break-words text-md">{it.name}</p><p class="break-words text-sm text-danger">{it.why}</p></div>)}</Section> : null}
    </div>
  );
}
function Line({ row, goes }: { row: JobRow; goes?: () => void }) {
  const says = saysOf(row), machine = useViews((views) => machineName(views, row.job)), needs = goes || !waits(row) ? "" : row.last!.needs_you!.join(" · ");
  return <Row title={row.name} sub={[machine, needs || row.last?.headline || row.schedule_words].filter(Boolean).join(" · ")} end={says ? <Badge tone={says[1]}>{says[0]}</Badge> : <span class="text-sm text-muted">{ago(endOf(row.last))}</span>} onClick={goes} />;
}

/** What each button does is said with the run that the user saw. */
function Job({ row }: { row: JobRow }) {
  const page = usePage(), { job, last, current, note } = row, says = saysOf(row), which = { job };
  const owner = useViews((views) => row.owner_name ?? (row.project && spaceName(views, row.project))), next = row.next && row.enabled && !row.paused ? `next ${new Date(row.next).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short", hour: "numeric", minute: "2-digit" })}` : "";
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
      </div>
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
      {last ? (
        <May command="job.report">
          <Section title={`Last run ${ago(endOf(last))}`}>
            <Read command="job.report" args={{ job, run: last.run }}>{({ text, truncated }) => <div class="px-3"><Markdown src={text || last.headline || "No report."} />{truncated ? <Empty>It goes on: this is only its beginning.</Empty> : null}</div>}</Read>
          </Section>
        </May>
      ) : null}
      {note?.prompt ? <Section title="What it does"><p class="whitespace-pre-wrap break-words px-3 text-md text-secondary">{note.prompt}</p></Section> : null}
    </div>
  );
}
