// The same agent beside its tab and in the Tabs sheet. Activity is the core's, never guessed from the transcript.

import type { ActivityState, AgentId, AgentRow, TabRow, Todo } from "../../net/protocol.ts";
import { Button, Empty, Row, Section } from "../../ui/kit.tsx";
import { usePage, useViews } from "../app/context.ts";
import { Markdown } from "../doc/Markdown.tsx";
import { keyOf, type Act } from "../store/page.ts";
import { rowsOf, type AgentTab } from "../store/select.ts";
import { ActionItems } from "./Answer.tsx";
import { MarkBadge, May, nameOf, Read, Run } from "./look.tsx";

function activity(it: ActivityState): string {
  switch (it.state) {
    case "not_started": return "Not started";
    case "working": return "Working";
    case "waiting_on_background": return "Waiting on background tasks";
    case "needs_user": return it.waits_for ? `Needs you · ${it.waits_for.replaceAll("_", " ")}` : "Needs you";
    case "parked": return "Paused · usage limit reached";
    case "idle": return it.after ? `Idle · ${it.after}` : "Idle";
    case "unknown": return "Activity unknown";
    case "exited": return `Ended · ${it.outcome.result}`;
  }
}

export function Agent({ tab, shows, showActionItems = true }: { tab: TabRow; shows: AgentTab; showActionItems?: boolean }) {
  const { banner, todos, agent } = shows, row = useViews((v) => v.agents?.[agent]);
  return <>
    <Section title="Agent" end={<MarkBadge mark={tab.mark} />}>
      {row ? <Details row={row} /> : <Empty>Starting…</Empty>}
      {banner && <div key={`${banner.kind}:${banner.revision ?? ""}:${banner.text}`} class="flex flex-wrap items-center gap-2 px-3 text-md text-warning">
        {banner.text}{banner.revision !== undefined && <Run command="agent.dismiss_banner" args={{ agent: agent as `agt_${string}`, kind: banner.kind, revision: banner.revision }}>Dismiss banner</Run>}
      </div>}
    </Section>
    {showActionItems && shows.action_items?.length ? <Section title="Action items"><div class="flex flex-col gap-3 px-3"><ActionItems tab={tab.tab} shows={shows} /></div></Section> : null}
    {todos?.length ? <Section title="Todos"><Todos rows={todos} /></Section> : null}
  </>;
}

function Details({ row }: { row: AgentRow }) {
  const page = usePage(), { tasks, context } = row, agent = row.agent as `agt_${string}`;
  const children = useViews((v) => rowsOf(v.agents).filter((it) => it.parent === agent));
  const read: Act = ["asks", { is: "read", agent: row.agent }];
  return <>
    <div class="flex flex-col gap-1 break-words px-3 text-md">
      <p>{[nameOf(row.harness), row.model, row.thinking].filter(Boolean).join(" · ")}</p>
      <p>{activity(row.activity)}{row.stalled ? " · Stalled" : ""}</p>
      {context && <p class="text-sm text-secondary">Context: {context.estimated ? "about " : ""}{context.used} / {context.window}</p>}
      <div class="flex flex-wrap gap-2">
        <May command="agent.status"><Button key={keyOf(read)} onClick={() => page.does(read)}>Read</Button></May>
        {row.activity.state !== "exited" && row.activity.state !== "not_started" && <Run command="agent.stop" args={{ agent }} intent="danger">Stop agent</Run>}
      </div>
    </div>
    {tasks?.length ? <Section title="Tasks">{tasks.map((it) => <Row key={it.task} title={it.title} sub={[it.kind, it.outcome?.result ?? (it.ended !== undefined ? "Ended" : "Running"), it.last_output].filter(Boolean).join(" · ")} />)}</Section> : null}
    {children.length ? <Section title="Subagents">{children.map((it) => <Row key={it.agent} title={it.title || nameOf(it.harness)} sub={activity(it.activity)} />)}</Section> : null}
  </>;
}

export const Todos = ({ rows }: { rows: Todo[] }) => <>{rows.map((it, i) => <Row key={i} title={it.text} sub={it.state === "working" ? it.doing || "Working" : it.state === "done" ? "Done" : "Pending"} />)}</>;

export function Response({ agent }: { agent: AgentId }) {
  const since = useViews((v) => v.agents?.[agent]?.last_message);
  return <May command="agent.status"><Read command="agent.status" since={since} args={{ agent: agent as `agt_${string}`, tail: 20 }}>{({ result, tail }) => {
    const text = result || tail?.slice().reverse().find((it) => it.speaker === "agent")?.text;
    return text ? <Markdown src={text} /> : <Empty>No response yet.</Empty>;
  }}</Read></May>;
}
