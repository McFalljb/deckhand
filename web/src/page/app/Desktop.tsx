// A wide page: the pages and the open sessions at the left, the work in the middle, and what the agent there says at the right.

import type { JSX } from "preact";
import type { SessionRow } from "../../net/protocol.ts";
import { IS_MAC } from "../../app/ctx.ts";
import { Icon } from "../../app/icons.tsx";
import { Badge, Button, Row, Section } from "../../ui/kit.tsx";
import { Inspector } from "../screens/Inspector.tsx";
import { Dot, SessionTitle } from "../screens/look.tsx";
import { NewButton } from "../screens/NewSession.tsx";
import { TabStrip, Work } from "../screens/Session.tsx";
import type { PageName } from "../store/page.ts";
import { CHATS, everyProject, sessionsIn, spaceName, type Space } from "../store/select.ts";
import { Bell, PAGE_NAMES, PAGES, SettingsButton, useCount } from "./Compact.tsx";
import { useGoes, useHost, usePage, usePlace, useUi, useViews } from "./context.ts";

export function Desktop() {
  const hasSidebar = useUi((it) => it.hasSidebar), hasInspector = useUi((it) => it.hasInspector), page = useUi((it) => it.page), isWork = usePlace() !== null, { Body } = PAGES[page];
  return (
    <>
      <TopBar />
      <div class="flex min-h-0 flex-1">
        {hasSidebar ? <Sidebar /> : null}
        <main class="flex min-h-0 min-w-0 flex-1 flex-col">
          {isWork ? <><TabStrip /><Work /></> : <div key={page} class="min-h-0 flex-1 overflow-y-auto"><div class="mx-auto w-full max-w-3xl py-3"><Body /></div></div>}
        </main>
        {hasInspector && isWork ? <Inspector /> : null}
      </div>
    </>
  );
}
function TopBar() {
  const page = usePage(), { ui } = page, hasSidebar = useUi((it) => it.hasSidebar), hasInspector = useUi((it) => it.hasInspector);
  return (
    <header class="flex shrink-0 items-center gap-1 border-b border-default bg-panel px-2 py-1">
      <Button intent="ghost" icon="sidebar" label={hasSidebar ? "Hide sidebar" : "Show sidebar"} onClick={() => ui.setState({ hasSidebar: !hasSidebar })} />
      <span class="min-w-0 flex-1 truncate px-1 text-md font-semibold">{useHost()}</span>
      <Button icon="search" class="fine:min-w-64 fine:justify-start" label="Search" onClick={() => page.seeks("")}>
        <span class="flex-1 text-left text-md text-muted max-lg:hidden">Search</span>
        <kbd class="text-xs text-muted">{IS_MAC ? "⌘K" : "Ctrl K"}</kbd>
      </Button>
      <span class="flex-1" />
      <Bell hasNumber />
      <SettingsButton />
      <Button intent="ghost" icon="panel" label={hasInspector ? "Hide inspector" : "Show inspector"} class="max-lg:hidden" onClick={() => ui.setState({ hasInspector: !hasInspector })} />
    </header>
  );
}

/** Of the projects only those with something open, also hidden ones. The page of them has the rest. */
function Sidebar() {
  const all = useViews((views): Space[] => [...everyProject(views).map((it) => it.project), CHATS]);
  return (
    <aside aria-label="Sessions" class="flex w-64 shrink-0 flex-col gap-3 overflow-y-auto border-r border-default bg-panel p-2">
      <nav aria-label="Deckhand" class="flex flex-col">{PAGE_NAMES.map((it) => <PageLink key={it} name={it} />)}</nav>
      <NewButton>New session</NewButton>
      {all.map((it) => <Open key={it} space={it} />)}
    </aside>
  );
}
function PageLink({ name }: { name: PageName }) {
  const page = usePage(), isHere = useUi((it) => it.page === name), isWork = usePlace() !== null, count = useCount(name), { title, icon } = PAGES[name];
  return <Row lead={<Icon name={icon} class="text-muted" />} title={title} on={isHere && !isWork} end={count ? <Badge tone="warning">{count}</Badge> : null} onClick={() => page.toPage(name)} />;
}
function Open({ space }: { space: Space }): JSX.Element | null {
  const rows = useViews(sessionsIn(space)), name = useViews((views) => spaceName(views, space));
  if (!rows.length) return null;
  return <Section title={name}>{rows.map((it) => <OpenRow key={it.session} row={it} />)}</Section>;
}
function OpenRow({ row }: { row: SessionRow }) {
  const isOn = usePlace()?.session === row.session;
  return <Row lead={<Dot mark={row.mark} />} title={<SessionTitle row={row} />} on={isOn} onClick={useGoes(row.session)} />;
}
