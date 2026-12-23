// The wide page: the sidebar (pages, and every workspace's open sessions), the work in the middle,
// and the inspector (what needs the user, and what the open session's agent is doing).

import { shallow, useApp } from "../store/hooks.ts";
import { currentSession, currentTab, openSessions, agentOf, sessionRow } from "../store/select.ts";
import type { Page, PanelAction, PanelRow, ProjectRow } from "../store/types.ts";
import { Badge, Button, cx, Dot, Empty, harnessName, Row, Section, stateOf, type Tone } from "../ui/kit.tsx";
import { NeedsYou } from "../views/Now.tsx";
import { ActionItemForm } from "../views/Answer.tsx";
import { TabStrip, Work } from "../views/Session.tsx";
import { editorPalette } from "../views/Editor.tsx";
import { PageBody, PAGES, usePageCount } from "./Compact.tsx";
import { IS_MAC, useClient } from "./ctx.ts";
import { Icon, type IconName } from "./icons.tsx";

export function Desktop() {
  const sidebar = useApp((s) => s.ui.sidebar);
  const inspector = useApp((s) => s.ui.inspector);
  const page = useApp((s) => s.ui.page);
  const work = useApp((s) => s.ui.session && currentSession(s) !== 0);
  return (
    <>
      <TopBar />
      <div class="flex min-h-0 flex-1">
        {sidebar ? <Sidebar /> : null}
        <main class="flex min-h-0 min-w-0 flex-1 flex-col">
          {work ? (
            <>
              <TabStrip />
              <Work />
            </>
          ) : (
            <div key={page} class="min-h-0 flex-1 overflow-y-auto"><div class="mx-auto w-full max-w-3xl py-3"><PageBody page={page} /></div></div>
          )}
        </main>
        {inspector && work ? <Inspector /> : null}
      </div>
    </>
  );
}

function TopBar() {
  const client = useClient();
  const { sidebar, inspector } = useApp((s) => ({ sidebar: s.ui.sidebar, inspector: s.ui.inspector }), shallow);
  const unread = useApp((s) => s.notifications.unread ?? 0);
  const host = useApp((s) => s.connection.host || s.desk.host_name || "Deckhand");
  const branch = useApp((s) => s.files.branch);
  return (
    <header class="flex shrink-0 items-center gap-1 border-b border-default bg-panel px-2 py-1">
      <Button intent="ghost" icon="sidebar" label={sidebar ? "Hide sidebar" : "Show sidebar"} onClick={() => client.toggle("sidebar")} />
      <span class="truncate px-1 text-md font-semibold">{host}</span>
      {branch ? <span class="truncate text-sm text-muted">{branch}</span> : null}
      <span class="flex-1" />
      <Button icon="search" class="fine:min-w-64 fine:justify-start" onClick={() => client.palette("")}>
        <span class="flex-1 text-left text-md text-muted">Search</span>
        <kbd class="text-xs text-muted">{IS_MAC ? "⌘K" : "Ctrl K"}</kbd>
      </Button>
      <span class="flex-1" />
      <Button intent="ghost" icon="bell" label={unread ? `Notifications, ${unread} not read` : "Notifications"} onClick={() => client.drawer("notices")}>{unread || null}</Button>
      <Button intent="ghost" icon="settings" label="Settings" onClick={() => client.drawer("settings")} />
      <Button intent="ghost" icon="panel" label={inspector ? "Hide inspector" : "Show inspector"} class="max-lg:hidden" onClick={() => client.toggle("inspector")} />
    </header>
  );
}

function PageLink({ page, title, icon }: { page: Page; title: string; icon: IconName }) {
  const client = useClient();
  const on = useApp((s) => s.ui.page === page && !s.ui.session);
  const n = usePageCount(page);
  return <Row lead={<Icon name={icon} class="text-muted" />} title={title} on={on} end={n ? <Badge tone="warning">{n}</Badge> : null} onClick={() => client.page(page)} />;
}

function Sidebar() {
  const client = useClient();
  // the workspaces with something open, in the core's order; the rest are on the Spaces page
  const projects = useApp((s) => (s.workspaces.items ?? []).filter((p) => openSessions(s).some((x) => x.project === p.id && !x.home)), shallow);
  return (
    <aside aria-label="Sessions" class="flex w-64 shrink-0 flex-col gap-3 overflow-y-auto border-r border-default bg-panel p-2">
      <nav aria-label="Deckhand" class="flex flex-col">{PAGES.map((p) => <PageLink key={p.page} {...p} />)}</nav>
      <Button icon="plus" onClick={() => client.drawer("new")}>New session</Button>
      {projects.map((p) => <SidebarProject key={p.id} p={p} />)}
    </aside>
  );
}

function SidebarProject({ p }: { p: ProjectRow }) {
  const client = useClient();
  const rows = useApp((s) => openSessions(s).filter((x) => x.project === p.id && !x.home), shallow);
  const current = useApp((s) => (s.ui.session ? currentSession(s) : 0));
  return (
    <Section title={p.display}>
      {rows.map((r) => <Row key={r.id} lead={<Dot of={r} />} title={r.title || "New session"} on={r.id === current} onClick={() => client.focusSession(r.id)} />)}
    </Section>
  );
}

function Inspector() {
  const session = useApp(currentSession);
  const tab = useApp(currentTab);
  const row = useApp(sessionRow(session));
  const agent = useApp(agentOf(tab));
  const outline = useApp((s) => s.files.outline_symbols) ?? [];
  const others = useApp((s) => openSessions(s).some((x) => x.attention_tier === "needs_you" && x.id !== session));
  const state = row && stateOf(row);
  return (
    <aside aria-label="Inspector" class="hidden w-80 shrink-0 flex-col gap-4 overflow-y-auto border-l border-default bg-panel py-3 lg:flex">
      {others ? <Section title="Needs you"><NeedsYou /></Section> : null}
      {agent ? (
        <Section title="Agent" end={state ? <Badge tone={state.tone}>{state.word}</Badge> : null}>
          <p class="px-3 text-md">{[harnessName(agent.harness), agent.model].filter(Boolean).join(" · ")}</p>
          {others ? null : <div class="flex flex-col gap-3 px-3">{agent.action_items?.map((x) => <ActionItemForm key={x.id} item={x} tab={agent.tab} />)}</div>}
        </Section>
      ) : null}
      {agent?.panels?.map((p) => <Section key={p.id} title={p.title}>{p.rows.map((r) => <PanelLine key={r.id} tab={agent.tab} panel={p.id} r={r} />)}</Section>)}
      {outline.length ? <Section title="Outline">{outline.map((x, i) => <Row key={i} title={<span class={cx(x.depth > 0 && "pl-3")}>{x.name}</span>} sub={x.kind} onClick={() => void editorPalette("goto_symbol", tab, 0, x.line)} />)}</Section> : null}
      {!others && !agent && !outline.length ? <Empty>Nothing to show for this tab.</Empty> : null}
    </aside>
  );
}

const TONES: Record<string, Tone> = { warn: "warning", warning: "warning", error: "danger", danger: "danger", ok: "success", success: "success", info: "info", accent: "info" };
function PanelLine({ tab, panel, r }: { tab: number; panel: string; r: PanelRow }) {
  const client = useClient();
  if (r.head) return <p class="px-3 pt-1 text-sm font-semibold text-secondary">{r.text || r.title}</p>;
  const act = (a: PanelAction) => {
    // an action that asks for text: the core refuses it without any
    const text = a.prompt ? window.prompt(a.prompt) : undefined;
    if (text === null) return;
    void client.run({ type: "panel.action", tab_id: tab, panel, row: r.id, action: a.id, ...(text === undefined ? {} : { text }) }, { key: `panel:${r.id}:${a.id}` });
  };
  return (
    <div class="flex flex-wrap items-center gap-2 px-3 py-1">
      <div class="min-w-0 flex-1">
        <p class="break-words text-md">{r.title || r.text}</p>
        {r.subtitle ? <p class="break-words text-sm text-muted">{r.subtitle}</p> : null}
      </div>
      {r.badge ? <Badge tone={TONES[r.tone ?? ""] ?? "plain"}>{r.badge}</Badge> : null}
      {client.can("panel.action") ? r.actions?.map((a) => <Button key={a.id} busy={`panel:${r.id}:${a.id}`} onClick={() => act(a)}>{a.label}</Button>) : null}
    </div>
  );
}
