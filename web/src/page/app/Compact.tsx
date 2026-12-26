// A phone: the pages with their row of buttons at the bottom, and the open session over all of the screen.

import type { Views } from "../../net/protocol.ts";
import { Icon, type IconName } from "../../app/icons.tsx";
import { Badge, Button, cx } from "../../ui/kit.tsx";
import { Atlas } from "../screens/Atlas.tsx";
import { Jobs } from "../screens/Jobs.tsx";
import { Dot, tabName } from "../screens/look.tsx";
import { Now } from "../screens/Now.tsx";
import { More, Work } from "../screens/Session.tsx";
import { Spaces } from "../screens/Spaces.tsx";
import type { PageName } from "../store/page.ts";
import { jobsHere } from "../store/select.ts";
import { usePage, usePlace, useSpace, useUi, useViews } from "./context.ts";

export const PAGES: { readonly [P in PageName]: { readonly title: string; readonly icon: IconName; readonly Body: () => preact.JSX.Element } } = {
  now: { title: "Now", icon: "now", Body: Now },
  spaces: { title: "Spaces", icon: "spaces", Body: Spaces },
  atlas: { title: "Atlas", icon: "atlas", Body: Atlas },
  jobs: { title: "Jobs", icon: "jobs", Body: Jobs },
};
export const PAGE_NAMES = Object.keys(PAGES) as PageName[];
const COUNTS: { readonly [P in PageName]: (views: Views) => number } = {
  now: ({ attention }) => attention?.rows.length ?? 0, spaces: () => 0, atlas: ({ atlas, attention }) => (attention?.proposals ?? 0) + (atlas?.unread ?? 0), jobs: (views) => jobsHere(views).reduce((n, it) => n + it.unread, 0),
};
/** What waits there for the user. */
export const useCount = (name: PageName): number => useViews(COUNTS[name]);

export function Compact() {
  const page = useUi((it) => it.page), { Body } = PAGES[page];
  if (usePlace()) return <OpenSession />;
  return (
    <>
      <Header />
      <main key={page} class="min-h-0 flex-1 overflow-y-auto overscroll-contain pb-4"><Body /></main>
      <nav aria-label="Deckhand" class="flex shrink-0 border-t border-default bg-panel pb-(--safe-bottom)">{PAGE_NAMES.map((it) => <NavButton key={it} name={it} />)}</nav>
    </>
  );
}
function NavButton({ name }: { name: PageName }) {
  const page = usePage(), isOn = useUi((it) => it.page === name), count = useCount(name), { title, icon } = PAGES[name];
  return (
    <button type="button" aria-current={isOn ? "page" : undefined} onClick={() => page.toPage(name)} class={cx("relative flex min-h-14 min-w-11 flex-1 touch-manipulation flex-col items-center justify-center gap-0.5 text-xs active:bg-active", isOn ? "font-semibold text-accent-text" : "text-secondary")}>
      <Icon name={icon} size={22} />
      {title}
      {count ? <span class="absolute left-1/2 top-1 ml-2"><Badge tone="warning">{count}</Badge></span> : null}
    </button>
  );
}
function Header() {
  const page = usePage(), name = useUi((it) => it.page), isIn = useSpace() !== null, isJob = useUi((it) => it.job !== null), isDeep = name === "spaces" ? isIn : name === "jobs" && isJob;
  return (
    <header class="flex shrink-0 items-center gap-1 border-b border-subtle bg-panel px-1 pt-(--safe-top)">
      {isDeep ? <Button intent="ghost" icon="back" label="Back" onClick={() => page.toPage(name)} /> : null}
      <span class="min-w-0 flex-1 truncate px-2 text-lg font-semibold">{PAGES[name].title}</span>
      <Button intent="ghost" icon="search" label="Search" onClick={() => page.seeks("")} />
      <Bell />
      <SettingsButton />
    </header>
  );
}
export function SettingsButton() {
  const page = usePage();
  return <Button intent="ghost" icon="settings" label="Settings" onClick={() => page.opens("settings")} />;
}
export function Bell({ hasNumber = false }: { hasNumber?: boolean }) {
  const page = usePage(), unread = useViews((views) => views.notifications?.unread ?? 0);
  return (
    <span class="relative flex">
      <Button intent="ghost" icon="bell" label={unread ? `Notifications, ${unread} not read` : "Notifications"} onClick={() => page.opens("notices")}>{(hasNumber && unread) || null}</Button>
      {unread && !hasNumber ? <span class="pointer-events-none absolute right-2 top-2 size-2 rounded-full bg-warning" /> : null}
    </span>
  );
}

function OpenSession() {
  const page = usePage(), place = usePlace(), row = useViews((views) => views.sessions?.[place?.session!]), name = useUi((it) => it.page), space = useUi((it) => it.space), job = useUi((it) => it.job);
  const tab = useViews((views) => { const it = views.tabs?.[place?.tab!]; return it && tabName(it)(views); });
  return (
    <>
      <header class="flex shrink-0 items-center border-b border-subtle bg-panel px-1 pt-(--safe-top)">
        <Button intent="ghost" icon="back" label="Back" onClick={() => page.toPage(name, space, job)} />
        <button type="button" aria-label="Switch session" onClick={() => page.opens("sessions")} class="flex min-h-11 min-w-11 flex-1 touch-manipulation items-center gap-2 px-1 text-left active:bg-active">
          {row ? <Dot mark={row.mark} /> : null}
          <span class="flex min-w-0 flex-col">
            <span class="truncate text-md font-semibold">{row?.title || "New session"}</span>
            <span class="truncate text-xs text-muted">{tab}</span>
          </span>
        </button>
        <Button intent="ghost" icon="tabs" label={`Tabs, ${row?.tabs.length ?? 0} open`} onClick={() => page.opens("tabs")}>{row?.tabs.length ?? 0}</Button>
        <More />
      </header>
      <main class="flex min-h-0 flex-1 flex-col pb-(--safe-bottom)"><Work /></main>
    </>
  );
}
