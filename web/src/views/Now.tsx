// Now: what needs the user first (answered here), then what is working, then what finished.

import { useClient } from "../app/ctx.ts";
import { shallow, useApp } from "../store/hooks.ts";
import { projectName, tier } from "../store/select.ts";
import type { SessionRow } from "../store/types.ts";
import { ago, Badge, Button, Card, Dot, Empty, harnessName, Row, Section, stateOf } from "../ui/kit.tsx";
import { Answers } from "./Answer.tsx";

export function SessionLine({ row, on }: { row: SessionRow; on?: boolean }) {
  const client = useClient();
  const project = useApp(projectName(row.project));
  return (
    <Row
      on={on}
      lead={<Dot of={row} />}
      title={row.title || "New session"}
      sub={[project, harnessName(row.harness ?? row.agent)].filter(Boolean).join(" · ")}
      end={<span class="text-sm text-muted">{ago(row.shown_at)}</span>}
      onClick={() => client.focusSession(row.id)}
    />
  );
}

function NeedsCard({ row }: { row: SessionRow }) {
  const client = useClient();
  const project = useApp(projectName(row.project));
  const s = stateOf(row);
  return (
    <Card>
      <div class="flex items-start gap-2">
        <div class="min-w-0 flex-1">
          <h3 class="truncate text-md font-semibold">{row.title || "New session"}</h3>
          <p class="truncate text-sm text-muted">{[project, harnessName(row.harness ?? row.agent)].filter(Boolean).join(" · ")}</p>
        </div>
        {s ? <Badge tone={s.tone}>{s.word}</Badge> : null}
        <Button intent="ghost" icon="terminal" label={`Open ${row.title || "the session"}`} onClick={() => client.focusSession(row.id)} />
      </div>
      <Answers session={row.id} />
    </Card>
  );
}

export function NeedsYou() {
  const rows = useApp(tier("needs_you"), shallow);
  if (!rows.length) return <Empty>Nothing needs you.</Empty>;
  return <div class="flex flex-col gap-2 px-1">{rows.map((r) => <NeedsCard key={r.id} row={r} />)}</div>;
}

export function Now() {
  const client = useClient();
  const needs = useApp((s) => tier("needs_you")(s).length);
  const working = useApp(tier("working"), shallow);
  const done = useApp(tier("done"), shallow);
  const jobs = useApp((s) => s.jobs.items?.filter((j) => j.needs_you?.length && !j.needs_you_handled) ?? [], shallow);
  const none = useApp((s) => s.rev !== null && !s.sessions.open?.some((x) => !x.home));
  return (
    <div class="flex flex-col gap-5 p-2">
      <Section title="Needs you" count={needs + jobs.length}>
        {needs || !jobs.length ? <NeedsYou /> : null}
        {jobs.map((j) => (
          <Row
            key={j.id}
            lead={<Badge tone="warning">Job</Badge>}
            title={j.name}
            sub={j.needs_you![0]}
            onClick={() => {
              client.page("jobs");
              client.job(j.id);
            }}
          />
        ))}
      </Section>
      {working.length ? <Section title="Working" count={working.length}>{working.map((r) => <SessionLine key={r.id} row={r} />)}</Section> : null}
      {done.length ? <Section title="Finished and idle">{done.map((r) => <SessionLine key={r.id} row={r} />)}</Section> : null}
      {none ? (
        <div class="flex flex-col items-start gap-3 px-3">
          <p class="text-md text-secondary">No session is open.</p>
          <Button intent="primary" icon="plus" onClick={() => client.drawer("new")}>
            New session
          </Button>
        </div>
      ) : null}
    </div>
  );
}
