// The open session: its tabs, and the one on the screen as what it is.

import { useEffect, useState } from "preact/hooks";
import type { TabId, TabRow, TabShows } from "../../net/protocol.ts";
import { Icon, type IconName } from "../../app/icons.tsx";
import { Button, cx, Empty, Row, TAP } from "../../ui/kit.tsx";
import { useGoes, useHost, usePage, usePlace, useUi, useViews } from "../app/context.ts";
import { isCovered, keyOf, type Page } from "../store/page.ts";
import { agentOf, canClose, hasUnsaved, isClosable, leader, machineName, tabsOf } from "../store/select.ts";
import { useMayEver } from "../use.ts";
import { Changes } from "./Changes.tsx";
import { Chat } from "./Chat.tsx";
import { AgentInfo } from "./Inspector.tsx";
import { Bars } from "./Plugins.tsx";
import { Dot, MarkBadge, May, nameOf, Press, tabName, wordOf } from "./look.tsx";
import { ReviewQueue } from "./Review.tsx";
import { SessionInfo } from "./SessionInfo.tsx";

const ICONS: { readonly [K in TabShows["kind"]]: IconName } = { shell: "terminal", agent: "now", doc: "file", changes: "changes", browser: "now", app: "now", atlas: "atlas" };
const TabMark = ({ row }: { row: TabRow }) => (row.mark === "quiet" ? <Icon name={ICONS[row.shows.kind]} size={16} class="text-muted" /> : <Dot mark={row.mark} />);

/** What is said of a tab, wherever it is listed. */
function useTab(row: TabRow) {
  const page = usePage(), goes = useGoes(row.session, row.tab), harness = useViews((views) => nameOf(agentOf(views, row.tab)?.harness)), mayClose = useMayEver(page.core, "tab.close");
  const title = useViews(tabName(row)), canClose = useViews((views) => isClosable(views, row)) && mayClose, isUnsaved = useViews((views) => hasUnsaved(views, row));
  return { page, goes, harness, title, canClose, isUnsaved, closes: () => page.closes({ tab: row.tab }) };
}
const Unsaved = () => <span class="size-2 shrink-0 rounded-full bg-warning" role="img" aria-label="Unsaved changes" />;

/** Of a wide page. */
export function TabStrip() {
  const place = usePlace(), tabs = useViews(tabsOf(place?.session ?? null));
  return (
    <div class="flex shrink-0 items-center gap-1 border-b border-default bg-panel px-1">
      <div class="flex min-w-0 flex-1 overflow-x-auto [scrollbar-width:none]" role="tablist" aria-label="Tabs">{tabs.map((it) => <Tab key={it.tab} row={it} isOn={it.tab === place?.tab} />)}</div>
      <OpenFiles isSmall />
      <OpenChanges isSmall />
      <NewShell isSmall />
      <More />
    </div>
  );
}
function Tab({ row, isOn }: { row: TabRow; isOn: boolean }) {
  const { goes, title, canClose, isUnsaved, closes } = useTab(row);
  return (
    <div class={cx("group flex shrink-0 items-center border-b-2", isOn ? "border-focus" : "border-transparent")}>
      <button
        type="button"
        role="tab"
        aria-selected={isOn}
        class={cx(TAP, "flex max-w-56 cursor-pointer items-center gap-2 rounded-md px-2 hover:bg-hover", isOn ? "text-primary" : "text-secondary")}
        disabled={!goes}
        onClick={goes}
        onAuxClick={(event) => event.button === 1 && canClose && void closes()}
      >
        <TabMark row={row} />
        <span class="truncate text-md">{title}</span>
        {isUnsaved ? <Unsaved /> : null}
      </button>
      {canClose ? <Press command="tab.close" intent="ghost" icon="close" label={`Close ${title}`} class={isOn ? "" : "fine:opacity-0 fine:group-hover:opacity-100 fine:focus-visible:opacity-100"} does={closes} /> : null}
    </div>
  );
}
function NewShell({ isSmall }: { isSmall?: boolean }) {
  const page = usePage(), session = usePlace()?.session;
  return session ? <Press key={session} command="shell.open" icon="terminal" {...(isSmall ? { intent: "ghost", label: "New shell" } : { children: "New shell" })} does={() => page.newShell(session)} /> : null;
}
function OpenFiles({ isSmall }: { isSmall?: boolean }) {
  const page = usePage();
  return <Button key={keyOf(["opens", "files"])} icon="folder" {...(isSmall ? { intent: "ghost", label: "Files" } : { children: "Files" })} onClick={() => page.opens("files")} />;
}
function OpenChanges({ isSmall }: { isSmall?: boolean }) {
  const page = usePage(), session = usePlace()?.session;
  if (!session) return null;
  return (
    <Press
      key={keyOf(["run", "changes.open", { session }])}
      command="changes.open"
      icon="changes"
      {...(isSmall ? { intent: "ghost", label: "Changes" } : { children: "Changes" })}
      does={async () => {
        const ended = await page.run("changes.open", { session });
        if (ended.end === "ok" && page.core.can("tab.focus")) page.toSession(ended.reply.session, ended.reply.tab);
      }}
    />
  );
}
export function More() {
  const page = usePage(), place = usePlace();
  const unsentComments = useViews((views) => views.sessions?.[place?.session!]?.unsent_comments ?? 0);
  return (
    <span class="relative flex">
      <Button
        intent="ghost"
        icon="more"
        label={unsentComments > 0 ? `Session actions, ${unsentComments} pending ${unsentComments === 1 ? "comment" : "comments"}` : "Session actions"}
        onClick={() => page.opens("session")}
      />
      {unsentComments > 0 ? <span class="pointer-events-none absolute right-2 top-2 size-2 rounded-full bg-warning" role="img" aria-label="Pending comments" /> : null}
    </span>
  );
}

/** The same as a list, for a phone. */
export function TabList() {
  const place = usePlace(), tabs = useViews(tabsOf(place?.session ?? null));
  return (
    <>
      <div class="flex flex-col">{tabs.map((it) => <TabLine key={it.tab} row={it} isOn={it.tab === place?.tab} />)}</div>
      <div class="flex flex-wrap gap-2 px-3"><OpenFiles /><OpenChanges /><NewShell /></div>
      <AgentInfo sheet />
    </>
  );
}
function TabLine({ row, isOn }: { row: TabRow; isOn: boolean }) {
  const { goes, harness, title, canClose, isUnsaved, closes } = useTab(row);
  return (
    <div class="flex items-center">
      <div class="min-w-0 flex-1">
        <Row lead={<TabMark row={row} />} title={title} sub={wordOf(row.mark) || harness} end={isUnsaved ? <Unsaved /> : null} on={isOn} onClick={goes} />
      </div>
      {canClose ? <Press command="tab.close" intent="ghost" icon="close" label={`Close ${title}`} does={closes} /> : null}
    </div>
  );
}

/** What the user can do with the whole session. */
export function SessionActions() {
  const page = usePage(), place = usePlace(), row = useViews((views) => views.sessions?.[place?.session!]), { agent, isOff } = useViews((views) => leader(views, row));
  const mayBeClosed = useViews((views) => row !== undefined && canClose(views, row));
  const mayListComments = useMayEver(page.core, "comment.list");
  const [showQueue, setShowQueue] = useState(false);
  const [showInfo, setShowInfo] = useState(false);
  useEffect(() => { setShowInfo(false); setShowQueue(false); }, [place?.session]);
  if (!row) return <Empty>No session is open.</Empty>;
  if (showInfo && row.conversation) return <SessionInfo conversation={row.conversation} onBack={() => setShowInfo(false)} />;
  const { session } = row, isPinned = row.pinned !== undefined;
  const queueTab = place?.tab ?? row.active ?? row.tabs[0];
  const does = (what: (page: Page) => Promise<unknown>) => () => (page.opens(null), void what(page));
  return (
    <div key={`${session} ${agent} ${isPinned}`} class="flex flex-col">
      <p class="flex items-center gap-2 px-3 pb-2 text-md text-secondary"><span class="min-w-0 truncate">{row.title}</span><MarkBadge mark={row.mark} /></p>
      {row.conversation ? <May command="conversation.info"><Row title="Session info" onClick={() => setShowInfo(true)} /></May> : null}
      {mayListComments ? (
        <Row
          title={row.unsent_comments > 0 ? `Review Queue (${row.unsent_comments})` : "Review Queue"}
          sub={showQueue ? "Hide unsent comments" : "Review or send queued comments"}
          on={showQueue}
          onClick={() => setShowQueue(!showQueue)}
        />
      ) : null}
      {showQueue && mayListComments && queueTab ? <div class="px-2 pb-2"><ReviewQueue session={session} tab={queueTab} refreshKey={0} /></div> : null}
      <May command="session.pin"><Row title={isPinned ? "Unpin" : "Pin"} onClick={does(() => page.run("session.pin", { what: { kind: "session", session }, pinned: !isPinned }))} /></May>
      <May command="session.mark_unread"><Row title="Mark as not seen" onClick={does(() => page.run("session.mark_unread", { session, unread: true }))} /></May>
      {mayBeClosed ? <May command="session.hide"><Row title="Hide session" onClick={does(() => page.run("session.hide", { what: { kind: "session", session }, hidden: true }))} /></May> : null}
      {agent && isOff ? <May command="agent.resume"><Row title="Start its agent again" sub="It goes on with the conversation" onClick={does(() => page.resumesAgent(agent))} /></May> : null}
      {agent && !isOff ? <May command="agent.restart"><Row title="Restart its agent" sub="The conversation is kept" onClick={does(() => page.restarts(agent))} /></May> : null}
      {mayBeClosed ? <May command="session.close"><Row title={<span class="text-danger">Close session</span>} sub="Stops its tabs. The conversation stays in Earlier" onClick={does(() => page.closes({ session }))} /></May> : null}
    </div>
  );
}

// ---- the tab on the screen

export function Work() {
  const place = usePlace(), row = useViews((views) => views.tabs?.[place?.tab!]);
  if (!row || row.session !== place?.session) return <Empty>{place?.tab ? "Opening…" : "This session has no tab open."}</Empty>;
  return <><Bars /><Shown row={row} /></>;
}
/** (Every terminal has the same place here, so that whoever draws them can keep some of them.) */
function Shown({ row }: { row: TabRow }) {
  const { core, parts } = usePage(), { tab, shows } = row, isPhone = useUi((it) => it.isPhone), isFree = useUi((it) => !isCovered(it));
  const hasChat = useViews(({ chat }) => shows.kind === "agent" && !!chat?.[shows.agent]);
  switch (shows.kind) {
    case "shell":
    case "agent":
      return (
        <div class="flex min-h-0 flex-1 flex-col">
          {hasChat && shows.kind === "agent" ? <Chat key={shows.agent} row={row} agent={shows.agent} /> : <parts.Terminal core={core} tab={tab} isShown={isFree} />}
          <NotRunning key={tab} row={row} />
        </div>
      );
    case "doc":
      return <parts.Document key={tab} core={core} tab={tab} doc={shows.doc} isPhone={isPhone} />;
    case "changes":
      return <Changes key={tab} tab={tab} root={shows.root} session={row.session} />;
    default:
      return <Elsewhere tab={tab} what={shows.kind} />;
  }
}

/** The bar under the terminal of a program that has ended, or that has yet to start after Deckhand did. */
function NotRunning({ row }: { row: TabRow }) {
  const { page, canClose, closes } = useTab(row), { shows } = row, activity = useViews((views) => agentOf(views, row.tab)?.activity);
  const agent = shows.kind === "agent" ? (shows.agent as `agt_${string}`) : null;
  const state = shows.kind === "shell" ? shows.state : activity?.state;
  if (state !== "exited" && state !== "not_started") return null;
  const why = activity?.state === "exited" && activity.outcome.result === "failed" ? activity.outcome.message : undefined;
  return (
    <div class="flex shrink-0 flex-wrap items-center gap-2 border-t border-default bg-panel p-2">
      <span class="min-w-0 flex-1 text-md text-secondary">{why ?? (state === "exited" ? "This tab's program ended." : "Not started yet.")}</span>
      {agent ? <Press command="agent.resume" intent="primary" icon="reload" does={() => page.resumesAgent(agent)}>Start again</Press> : null}
      {canClose ? <Press command="tab.close" does={closes}>Close tab</Press> : null}
    </div>
  );
}
function Elsewhere({ tab, what }: { tab: TabId; what: "browser" | "app" | "atlas" }) {
  const name = { browser: "This browser tab", app: "This app", atlas: "This page of Atlas" }[what], here = useHost(), host = useViews((views) => machineName(views, tab)) || here;
  return (
    <div class="grid min-h-0 flex-1 place-items-center p-6">
      <div class="flex max-w-sm flex-col gap-1 text-center" role="note">
        <strong class="text-lg">Open on {host}</strong>
        <span class="text-md text-secondary">{name} runs in Deckhand's own window and does not show in a web browser.</span>
      </div>
    </div>
  );
}
