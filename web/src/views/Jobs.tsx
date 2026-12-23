// Jobs: every scheduled job, what each last said, and one looked into: run, stop, pause, its report.

import { useEffect, useState } from "preact/hooks";
import { useClient } from "../app/ctx.ts";
import { useApp } from "../store/hooks.ts";
import { machineName } from "../store/select.ts";
import type { JobRow, RemoteJobRow } from "../store/types.ts";
import { ago, Badge, Button, Card, Empty, Row, Section, type Tone } from "../ui/kit.tsx";
import { Markdown } from "./Doc.tsx";

export function Jobs() {
  const id = useApp((s) => s.ui.job);
  const job = useApp((s) => s.jobs.items?.find((j) => j.id === id));
  return job ? <Job j={job} /> : <JobList />;
}

function mark(j: JobRow): [string, Tone] | null {
  if (j.broken) return ["Broken", "danger"];
  if (j.needs_you?.length && !j.needs_you_handled) return ["Needs you", "warning"];
  if (j.running) return ["Running", "info"];
  if (j.queued) return ["Queued", "info"];
  if (/fail|error|timeout|over_limit/.test(j.last_status ?? "")) return ["Failed", "danger"];
  if (j.paused) return ["Paused", "plain"];
  if (j.enabled === false) return ["Off", "plain"];
  return j.unread ? [`${j.unread} new`, "success"] : null;
}

function JobList() {
  const client = useClient();
  const items = useApp((s) => s.jobs.items) ?? [];
  const remote = useApp((s) => s.jobs.remote) ?? [];
  const paused = useApp((s) => !!s.jobs.paused);
  const limit = useApp((s) => !!s.jobs.limit_reached);
  return (
    <div class="flex flex-col gap-5 p-2">
      {limit ? <Empty>The spending limit is reached. No job starts until it resets.</Empty> : null}
      <Section
        title="Jobs"
        count={items.length}
        end={items.length ? <Button busy={paused ? "jobs_resume" : "jobs_pause"} onClick={() => void client.run({ type: paused ? "jobs_resume" : "jobs_pause" })}>{paused ? "Resume all" : "Pause all"}</Button> : null}
      >
        {items.length ? null : <Empty>No jobs yet. Ask Atlas for one, or make one in Deckhand on the Mac.</Empty>}
        {items.map((j) => {
          const m = mark(j);
          return <Row key={j.id} title={j.name} sub={j.last_headline || j.schedule_text} end={m ? <Badge tone={m[1]}>{m[0]}</Badge> : <span class="text-sm text-muted">{ago(j.last_at)}</span>} onClick={() => client.job(j.id)} />;
        })}
      </Section>
      {remote.length ? <Section title="On other machines">{remote.map((j) => <Remote key={`${j.machine}:${j.id}`} j={j} />)}</Section> : null}
    </div>
  );
}

// Another machine's jobs are read here, and changed there.
function Remote({ j }: { j: RemoteJobRow }) {
  const machine = useApp(machineName(j.machine));
  return (
    <div class="flex flex-col px-3 py-2">
      <span class="text-md">{j.name}</span>
      <span class="text-sm text-muted">{[machine, j.last_headline || j.schedule_text].filter(Boolean).join(" · ")}</span>
    </div>
  );
}

function Job({ j }: { j: JobRow }) {
  const client = useClient();
  const run = useApp((s) => s.jobs.runs?.find((r) => r.job_id === j.id));
  const [report, setReport] = useState<{ text: string; error: string } | null>(null);
  // the last run's report, read again when another run ended
  useEffect(() => {
    if (!j.last_at) return;
    let live = true;
    void client.run({ type: "job_run_report", job: j.id }, { quiet: true }).then((r) => {
      if (!live) return;
      setReport({ text: String(r.data?.summary ?? ""), error: r.ok ? "" : r.error || "The report could not be read" });
    });
    return () => {
      live = false;
    };
  }, [j.id, j.last_at]);
  const m = mark(j);
  const act = (type: string, extra: object = {}) => ({ busy: `${type}:${j.id}`, onClick: () => void client.run({ type, job: j.id, ...extra }, { key: `${type}:${j.id}` }) });
  return (
    <div class="flex flex-col gap-5 p-2">
      <div class="flex flex-col gap-1 px-3">
        <h1 class="flex items-center gap-2 text-xl font-semibold"><span class="truncate">{j.name}</span>{m ? <Badge tone={m[1]}>{m[0]}</Badge> : null}</h1>
        <p class="text-sm text-muted">{[j.schedule_text, j.next_text && j.enabled && !j.paused ? `next ${j.next_text}` : "", j.owner, j.model].filter(Boolean).join(" · ")}</p>
      </div>
      <div class="flex flex-wrap gap-2 px-3">
        {j.running ? <Button intent="danger" icon="stop" {...act("job_stop")}>Stop</Button> : <Button intent="primary" icon="play" disabled={j.queued || j.broken} {...act("job_run_now")}>Run now</Button>}
        {j.paused ? <Button {...act("jobs_resume")}>Resume</Button> : <Button {...act("jobs_pause")}>Pause</Button>}
        <Button {...act("job_set_enabled", { on: j.enabled === false })}>{j.enabled === false ? "Turn on" : "Turn off"}</Button>
        {j.last_at ? <Button {...act("job_follow_up")}>Ask Atlas to follow up</Button> : null}
        {j.unread ? <Button {...act("job_mark_read")}>Mark as read</Button> : null}
      </div>
      {[j.error, j.paused_why, ...(j.warnings ?? [])].filter(Boolean).map((w) => <p key={w} class="px-3 text-md text-warning">{w}</p>)}
      {j.needs_you?.length && !j.needs_you_handled ? <Card class="mx-1"><h2 class="text-sm font-semibold text-warning">Needs you</h2>{j.needs_you.map((w) => <p key={w} class="text-md">{w}</p>)}<div class="flex"><Button {...act("job_mark_read", { dismiss: true })}>Mark as handled</Button></div></Card> : null}
      {run ? (
        <Section title="Running now">
          {j.progress ? <p class="px-3 text-md">{j.progress}</p> : null}
          {run.log_tail ? <pre class="mx-1 max-h-72 overflow-auto whitespace-pre-wrap rounded-md bg-subtle p-2 font-mono text-code">{run.log_tail}</pre> : null}
        </Section>
      ) : null}
      {j.last_at ? <Section title={`Last run ${ago(j.last_at)}`}>{!report ? <Empty>Reading…</Empty> : report.error ? <Empty>{report.error}</Empty> : <Markdown src={report.text || j.last_headline || "No report."} />}</Section> : null}
      {j.prompt ? <Section title="What it does"><p class="whitespace-pre-wrap px-3 text-md text-secondary">{j.prompt}</p></Section> : null}
    </div>
  );
}
