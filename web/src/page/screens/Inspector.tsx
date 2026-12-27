// At the side of a wide page: what needs the user elsewhere, and what the agent of this tab says of itself.

import type { AgentId, AgentPanel, PanelRow, PanelRowAction, Tone as CoresTone } from "../../net/protocol.ts";
import { Badge, Empty, Section, type Tone } from "../../ui/kit.tsx";
import { usePage, usePlace, useViews } from "../app/context.ts";
import { agentTab } from "../store/select.ts";
import { ActionItems } from "./Answer.tsx";
import { MarkBadge, nameOf, Press } from "./look.tsx";
import { NeedsYou } from "./Now.tsx";

export function Inspector() {
  const place = usePlace(), tab = useViews((views) => views.tabs?.[place?.tab!]), shows = useViews((views) => agentTab(views, place?.tab)), agent = useViews((views) => views.agents?.[shows?.agent!]);
  const needsElsewhere = useViews((views) => views.attention?.rows.some((it) => it.session !== place?.session) ?? false);
  return (
    <aside aria-label="Inspector" class="hidden w-80 shrink-0 flex-col gap-4 overflow-y-auto border-l border-default bg-panel py-3 lg:flex">
      {needsElsewhere ? <Section title="Needs you"><NeedsYou /></Section> : null}
      {agent ? (
        <Section title="Agent" end={tab ? <MarkBadge mark={tab.mark} /> : null}>
          <p class="px-3 text-md">{[nameOf(agent.harness), agent.model].filter(Boolean).join(" · ")}</p>
        </Section>
      ) : null}
      {tab && shows && !needsElsewhere ? <div class="flex flex-col gap-3 px-3"><ActionItems tab={tab.tab} shows={shows} /></div> : null}
      {shows?.panels?.map((it) => <Section key={it.panel} title={it.title}>{it.rows.map((row) => <Line key={row.id} agent={shows.agent} panel={it} row={row} />)}</Section>)}
      {needsElsewhere || shows ? null : <Empty>Nothing to show for this tab.</Empty>}
    </aside>
  );
}

const TONES: { readonly [T in CoresTone]: Tone } = { neutral: "plain", accent: "info", success: "success", warning: "warning", danger: "danger", info: "info" };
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
  const page = usePage();
  const does = async () => {
    const text = action.prompt ? window.prompt(action.prompt) : undefined;
    if (text === null || (action.asks_first && !window.confirm(`${action.label}?`))) return;
    await page.run("panel.action", { agent: agent as `agt_${string}`, panel: panel.panel, rev: panel.rev, row, action: action.id, ...(text === undefined ? {} : { text }) });
  };
  return <Press command="panel.action" intent={action.tone === "danger" ? "danger" : "plain"} does={does}>{action.label}</Press>;
}
