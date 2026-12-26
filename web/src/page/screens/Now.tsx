// Now: what needs the user first, in the core's order and answered here, then what is at work, then the rest.

import type { AttentionRow } from "../../net/protocol.ts";
import { Button, Card, Empty, Section } from "../../ui/kit.tsx";
import { useGoes, usePage, useViews } from "../app/context.ts";
import { atRest, jobsHere } from "../store/select.ts";
import { FromAgent, There, Waiting } from "./Answer.tsx";
import { about, MarkBadge, SessionLine } from "./look.tsx";

/** `isFirst`: of those about its tab. What the agent there says stands only in that one. */
function Needing({ row, isFirst }: { row: AttentionRow; isFirst: boolean }) {
  const { session, tab, ask, job } = row, page = usePage(), there = useGoes(session, tab), isHere = useViews((views) => jobsHere(views).some((it) => it.job === job)), goes = isHere ? () => page.toPage("jobs", null, job) : there;
  const asked = useViews((views) => views.confirmations?.[ask!]), sub = useViews((views) => (views.sessions?.[session!] ? about(views.sessions[session!]!)(views) : (views.jobs?.jobs.find((it) => it.job === job)?.last?.needs_you?.[0] ?? "")));
  return (
    <Card>
      <div class="flex items-start gap-2">
        <div class="min-w-0 flex-1">
          <h3 class="truncate text-md font-semibold">{row.title || "New session"}</h3>
          <p class="truncate text-sm text-muted">{sub}</p>
        </div>
        <MarkBadge mark={row.mark} />
        {goes ? <Button intent="ghost" icon="terminal" label={`Open ${row.title || "the session"}`} onClick={goes} /> : null}
      </div>
      {asked ? <Waiting row={asked} /> : tab && row.mark === "waiting" ? <There goes={goes} /> : null}
      {tab && isFirst ? <FromAgent tab={tab} title={row.title} waits={asked !== undefined || row.mark === "waiting"} /> : null}
    </Card>
  );
}
export function NeedsYou() {
  const rows = useViews((views) => views.attention?.rows ?? []);
  if (!rows.length) return <Empty>Nothing needs you.</Empty>;
  const key = ({ ask, tab, session, job, service, title }: AttentionRow) => [ask, tab, session, job, service, title].join(" ");
  return <div class="flex flex-col gap-2 px-1">{rows.map((row, n) => <Needing key={key(row)} row={row} isFirst={rows.findIndex((it) => it.tab === row.tab) === n} />)}</div>;
}

export function Now() {
  const needs = useViews((views) => views.attention?.rows.length ?? 0), working = useViews((views) => atRest(views, true)), rest = useViews((views) => atRest(views, false));
  return (
    <div class="flex flex-col gap-5 p-2">
      <Section title="Needs you" count={needs}><NeedsYou /></Section>
      {working.length ? <Section title="Working" count={working.length}>{working.map((it) => <SessionLine key={it.session} row={it} />)}</Section> : null}
      {rest.length ? <Section title="Finished and idle">{rest.map((it) => <SessionLine key={it.session} row={it} />)}</Section> : null}
      {needs || working.length || rest.length ? null : <Empty>No session is open.</Empty>}
    </div>
  );
}
