// The phone's page: four tabs at the bottom, and the open session full screen over them.

import { useApp } from "../store/hooks.ts";
import { currentSession, currentTab, sessionRow, tabRow, tabsOf } from "../store/select.ts";
import type { Page } from "../store/types.ts";
import { Badge, Button, cx, Dot } from "../ui/kit.tsx";
import { Atlas } from "../views/Atlas.tsx";
import { Jobs } from "../views/Jobs.tsx";
import { Now } from "../views/Now.tsx";
import { tabTitle, Work } from "../views/Session.tsx";
import { Spaces } from "../views/Spaces.tsx";
import { useClient } from "./ctx.ts";
import { Icon, type IconName } from "./icons.tsx";

export const PAGES: { page: Page; title: string; icon: IconName }[] = [
  { page: "now", title: "Now", icon: "now" },
  { page: "spaces", title: "Spaces", icon: "spaces" },
  { page: "atlas", title: "Atlas", icon: "atlas" },
  { page: "jobs", title: "Jobs", icon: "jobs" },
];

export function usePageCount(page: Page): number {
  return useApp((s) =>
    page === "now" ? s.attention.needing_you ?? 0 : page === "atlas" ? (s.atlas.pending ?? 0) + (s.atlas.unread ?? 0) : page === "jobs" ? s.jobs.unread ?? 0 : 0,
  );
}

export function PageBody({ page }: { page: Page }) {
  switch (page) {
    case "now": return <Now />;
    case "spaces": return <Spaces />;
    case "atlas": return <Atlas />;
    case "jobs": return <Jobs />;
  }
}

function NavTab({ page, title, icon }: (typeof PAGES)[number]) {
  const client = useClient();
  const on = useApp((s) => s.ui.page === page);
  const n = usePageCount(page);
  return (
    <button type="button" aria-current={on ? "page" : undefined} onClick={() => client.page(page)} class={cx("relative flex min-h-14 min-w-11 flex-1 touch-manipulation flex-col items-center justify-center gap-0.5 text-xs active:bg-active", on ? "font-semibold text-accent-text" : "text-secondary")}>
      <Icon name={icon} size={22} />
      {title}
      {n ? <span class="absolute left-1/2 top-1 ml-2"><Badge tone="warning">{n}</Badge></span> : null}
    </button>
  );
}

export function Compact() {
  const session = useApp((s) => s.ui.session && currentSession(s) !== 0);
  const page = useApp((s) => s.ui.page);
  if (session) return <OpenSession />;
  return (
    <>
      <PageHeader />
      <main key={page} class="min-h-0 flex-1 overflow-y-auto overscroll-contain pb-4"><PageBody page={page} /></main>
      <nav aria-label="Deckhand" class="flex shrink-0 border-t border-default bg-panel pb-(--safe-bottom)">{PAGES.map((p) => <NavTab key={p.page} {...p} />)}</nav>
    </>
  );
}

function PageHeader() {
  const client = useClient();
  const page = useApp((s) => s.ui.page);
  const deep = useApp((s) => (s.ui.page === "spaces" && s.ui.project !== 0) || (s.ui.page === "jobs" && s.ui.job !== ""));
  const unread = useApp((s) => s.notifications.unread ?? 0);
  return (
    <header class="flex shrink-0 items-center gap-1 border-b border-subtle bg-panel px-1 pt-(--safe-top)">
      {deep ? <Button intent="ghost" icon="back" label="Back" onClick={() => client.page(page)} /> : null}
      <span class="min-w-0 flex-1 truncate px-2 text-lg font-semibold">{PAGES.find((p) => p.page === page)!.title}</span>
      <Button intent="ghost" icon="search" label="Search" onClick={() => client.palette("")} />
      <span class="relative flex">
        <Button intent="ghost" icon="bell" label={unread ? `Notifications, ${unread} not read` : "Notifications"} onClick={() => client.drawer("notices")} />
        {unread ? <span class="pointer-events-none absolute right-2 top-2 size-2 rounded-full bg-warning" /> : null}
      </span>
      <Button intent="ghost" icon="settings" label="Settings" onClick={() => client.drawer("settings")} />
    </header>
  );
}

function OpenSession() {
  const client = useClient();
  const id = useApp(currentSession);
  const row = useApp(sessionRow(id));
  const tab = useApp((s) => tabRow(currentTab(s))(s));
  const count = useApp((s) => tabsOf(id)(s).length);
  const files = useApp((s) => s.ui.files);
  const back = () => (files ? client.files(false) : client.page(client.state.ui.page));
  return (
    <>
      <header class="flex shrink-0 items-center border-b border-subtle bg-panel px-1 pt-(--safe-top)">
        <Button intent="ghost" icon="back" label="Back" onClick={back} />
        <button type="button" aria-label="Switch session" onClick={() => client.drawer("sessions")} class="flex min-h-11 min-w-11 flex-1 touch-manipulation items-center gap-2 px-1 text-left active:bg-active">
          {row ? <Dot of={row} /> : null}
          <span class="flex min-w-0 flex-col">
            <span class="truncate text-md font-semibold">{row?.title || "New session"}</span>
            <span class="truncate text-xs text-muted">{files ? "Files" : tab ? tabTitle(tab) : ""}</span>
          </span>
        </button>
        <Button intent="ghost" icon="tabs" label={`Tabs, ${count} open`} onClick={() => client.drawer("tabs")}>{count}</Button>
        <Button intent="ghost" icon="more" label="Session actions" onClick={() => client.drawer("more")} />
      </header>
      <main class="flex min-h-0 flex-1 flex-col pb-(--safe-bottom)"><Work /></main>
    </>
  );
}
