// At the side of a wide page: what needs the user elsewhere, and what the agent of this tab says of itself.

import type { AgentId, AgentPanel, PanelRow, PanelRowAction } from "../../net/protocol.ts";
import { Badge, Empty, Section } from "../../ui/kit.tsx";
import { usePage, usePlace, useViews } from "../app/context.ts";
import { keyOf } from "../store/page.ts";
import { agentTab } from "../store/select.ts";
import { Agent } from "./Agent.tsx";
import { Chat } from "./Chat.tsx";
import { Press, TONES } from "./look.tsx";
import { NeedsYou } from "./Now.tsx";

export function Inspector() {
  const place = usePlace(), shows = useViews((views) => agentTab(views, place?.tab));
  const needsElsewhere = useViews((views) => views.attention?.rows.some((it) => it.session !== place?.session) ?? false);
  const shownInNeeds = useViews((views) => needsElsewhere && !!place?.tab && (views.attention?.rows.some((it) => it.tab === place.tab) ?? false));
  return (
    <aside aria-label="Inspector" class="hidden w-80 shrink-0 flex-col gap-4 overflow-y-auto border-l border-default bg-panel py-3 lg:flex">
      {needsElsewhere ? <Section title="Needs you"><NeedsYou /></Section> : null}
      <AgentInfo showActionItems={!shownInNeeds} />
      {needsElsewhere || shows ? null : <Empty>Nothing to show for this tab.</Empty>}
    </aside>
  );
}

export function AgentInfo({ sheet = false, showActionItems = true }: { sheet?: boolean; showActionItems?: boolean }) {
  const place = usePlace(), tab = useViews((views) => views.tabs?.[place?.tab!]), shows = useViews((views) => agentTab(views, place?.tab));
  const hasChat = useViews((views) => !!views.chat?.[shows?.agent!]);
  if (!tab || !shows) return null;
  return <>
    <Agent tab={tab} shows={shows} showActionItems={showActionItems} />
    {sheet && hasChat && <div class="flex h-[50vh] shrink-0 flex-col"><Chat row={tab} agent={shows.agent} /></div>}
    {shows.panels?.map((it) => <Section key={it.panel} title={it.title}>{it.rows.map((row) => <Line key={row.id} agent={shows.agent} panel={it} row={row} />)}</Section>)}
  </>;
}

function Line({ agent, panel, row }: { agent: AgentId; panel: AgentPanel; row: PanelRow }) {
  if (row.heading) return <p class="px-3 pt-1 text-sm font-semibold text-secondary">{row.text}</p>;
  return (
    <div class="flex flex-wrap items-center gap-2 px-3 py-1">
      <div class="min-w-0 flex-1">
        <p class="break-words text-md">{row.title ?? row.text}</p>
        {row.subtitle ? <p class="break-words text-sm text-muted">{row.subtitle}</p> : null}
      </div>
      {row.badge ? <Badge tone={TONES[row.tone ?? "neutral"]}>{row.badge}</Badge> : null}
      {row.actions?.map((it) => <Action key={it.id} agent={agent} panel={panel} row={row.id} action={it} />)}
    </div>
  );
}
function Action({ agent, panel, row, action }: { agent: AgentId; panel: AgentPanel; row: string; action: PanelRowAction }) {
  const page = usePage(), args = { agent: agent as `agt_${string}`, panel: panel.panel, rev: panel.rev, row, action: action.id };
  const does = async () => {
    const text = action.prompt ? window.prompt(action.prompt) : undefined;
    if (text === null || (action.asks_first && !window.confirm(`${action.label}?`))) return;
    await page.run("panel.action", { ...args, ...(text === undefined ? {} : { text }) });
  };
  return <Press key={keyOf(["run", "panel.action", args])} command="panel.action" intent={action.tone === "danger" ? "danger" : "plain"} does={does}>{action.label}</Press>;
}
