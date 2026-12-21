// The open session: its tabs, and the one on screen as what it is: a live terminal, an editor (read
// only on a phone), a Markdown file, a checkout's changes. What lives only in Deckhand's own window
// (a browser tab, an app) says so.

import { useClient } from "../app/ctx.ts";
import { TermPane, TouchTerm, useTouchTyping } from "../app/Term.tsx";
import { Icon, type IconName } from "../app/icons.tsx";
import { shallow, useApp } from "../store/hooks.ts";
import { currentSession, currentTab, filesRoot, machineName, mainTab, sessionRow, tabRow, tabsOf } from "../store/select.ts";
import type { TabRow } from "../store/types.ts";
import { Badge, Button, cx, Dot, Empty, harnessName, Row, stateOf, tabState, TAP } from "../ui/kit.tsx";
import { Changes } from "./Changes.tsx";
import { DocView, useLive } from "./Doc.tsx";
import { Editor } from "./Editor.tsx";
import { Files } from "./Files.tsx";
import { Atlas } from "./Atlas.tsx";

const KIND_ICON: Partial<Record<TabRow["kind"], IconName>> = { shell: "terminal", editor: "file", markdown: "file", changes: "changes", atlas_view: "atlas" };
const TERMINAL = new Set<TabRow["kind"]>(["pi", "claude", "shell"]);
const closable = (t: TabRow, main: number) => !t.pinned && t.id !== main;
export const tabTitle = (t: TabRow) => t.title || harnessName(t.harness) || t.kind;

export function TabMark({ t }: { t: TabRow }) {
  if (tabState(t)) return <Dot of={{ ...t, working: t.agent === "working", error: t.agent === "error" }} />;
  return <Icon name={KIND_ICON[t.kind] ?? "now"} size={16} class="text-muted" />;
}

// The tab strip of a wide page.
export function TabStrip() {
  const client = useClient();
  const session = useApp(currentSession);
  const active = useApp(currentTab);
  const tabs = useApp(tabsOf(session), shallow);
  const main = useApp(mainTab(session));
  const files = useApp((s) => s.ui.files);
  return (
    <div class="flex shrink-0 items-center gap-1 border-b border-default bg-panel px-1">
      <div class="flex min-w-0 flex-1 overflow-x-auto [scrollbar-width:none]" role="tablist" aria-label="Tabs">
        {tabs.map((t) => {
          const on = t.id === active && !files;
          return (
            <div key={t.id} class={cx("group flex shrink-0 items-center border-b-2", on ? "border-focus" : "border-transparent")}>
              <button
                type="button"
                role="tab"
                aria-selected={on}
                class={cx(TAP, "flex max-w-56 cursor-pointer items-center gap-2 rounded-md px-2 hover:bg-hover", on ? "text-primary" : "text-secondary")}
                onClick={() => client.focusTab(t.id, session)}
                onAuxClick={(e) => e.button === 1 && closable(t, main) && void client.run({ type: "close_tab", tab_id: t.id })}
              >
                <TabMark t={t} />
                <span class="truncate text-md">{tabTitle(t)}</span>
                {t.dirty ? <span class="size-2 rounded-full bg-warning" role="img" aria-label="Unsaved changes" /> : null}
              </button>
              {closable(t, main) ? <Button intent="ghost" icon="close" label={`Close ${tabTitle(t)}`} class={on ? "" : "fine:opacity-0 fine:group-hover:opacity-100 fine:focus-visible:opacity-100"} busy={`close:${t.id}`} onClick={() => void client.run({ type: "close_tab", tab_id: t.id }, { key: `close:${t.id}` })} /> : null}
            </div>
          );
        })}
      </div>
      <SessionTools session={session} />
    </div>
  );
}

function SessionTools({ session }: { session: number }) {
  const client = useClient();
  const local = useApp((s) => sessionRow(session)(s)?.machine === 0);
  const files = useApp((s) => s.ui.files);
  if (!session) return null;
  return (
    <>
      <Button intent="ghost" icon="terminal" label="New shell" busy="new_shell_tab" onClick={() => void client.open({ type: "new_shell_tab", session })} />
      {local ? <Button intent="ghost" icon="changes" label="Changes" busy="changes_open" onClick={() => void client.open({ type: "changes_open", session })} /> : null}
      {local ? <Button intent="ghost" icon="folder" label="Files" class={files ? "bg-selected" : ""} onClick={() => client.files(!files)} /> : null}
      <Button intent="ghost" icon="more" label="Session actions" onClick={() => client.drawer("more")} />
    </>
  );
}

// The tabs as a list (a phone's drawer).
export function TabList() {
  const client = useClient();
  const session = useApp(currentSession);
  const active = useApp(currentTab);
  const tabs = useApp(tabsOf(session), shallow);
  const main = useApp(mainTab(session));
  const local = useApp((s) => sessionRow(session)(s)?.machine === 0);
  return (
    <>
      <div class="flex flex-col">
        {tabs.map((t) => (
          <div key={t.id} class="flex items-center">
            <div class="min-w-0 flex-1">
              <Row lead={<TabMark t={t} />} title={tabTitle(t)} sub={tabState(t)?.word ?? (t.status === "exited" ? "Exited" : harnessName(t.harness))} on={t.id === active} onClick={() => client.focusTab(t.id, session)} />
            </div>
            {closable(t, main) ? <Button intent="ghost" icon="close" label={`Close ${tabTitle(t)}`} busy={`close:${t.id}`} onClick={() => void client.run({ type: "close_tab", tab_id: t.id }, { key: `close:${t.id}` })} /> : null}
          </div>
        ))}
      </div>
      <div class="flex flex-wrap gap-2 px-3">
        <Button icon="terminal" busy="new_shell_tab" onClick={() => void client.open({ type: "new_shell_tab", session })}>New shell</Button>
        {local ? <Button icon="changes" busy="changes_open" onClick={() => void client.open({ type: "changes_open", session })}>Changes</Button> : null}
        {local ? <Button icon="folder" onClick={() => client.files(true)}>Files</Button> : null}
      </div>
    </>
  );
}

// What the user may do with the whole session.
export function SessionActions() {
  const client = useClient();
  const id = useApp(currentSession);
  const row = useApp(sessionRow(id));
  if (!row) return <Empty>No session is open.</Empty>;
  const act = (command: { type: string; [k: string]: unknown }) => () => {
    client.drawer("");
    void client.run(command);
  };
  const s = stateOf(row);
  return (
    <div class="flex flex-col">
      <p class="flex items-center gap-2 px-3 pb-2 text-md text-secondary">{row.title}{s ? <Badge tone={s.tone}>{s.word}</Badge> : null}</p>
      {row.pi_session_id ? <Row title={row.pinned ? "Unpin" : "Pin"} onClick={act({ type: "set_pinned", pi_session_id: row.pi_session_id, pinned: !row.pinned })} /> : null}
      {row.active_tab ? <Row title="Mark as not seen" onClick={act({ type: "set_unread", tab_id: row.active_tab, unread: true })} /> : null}
      {row.agent === "files" ? null : <Row title="Restart its agent" sub="The conversation is kept" onClick={act({ type: "restart_session", session: id })} />}
      {row.home ? null : <Row title={<span class="text-danger">Close session</span>} sub="Stops its tabs. The conversation stays in Earlier" onClick={act({ type: "close_session", session: id })} />}
    </div>
  );
}

export function Work() {
  const session = useApp(currentSession);
  const tab = useApp((s) => tabRow(currentTab(s))(s));
  const files = useApp((s) => s.ui.files);
  const cwd = useApp(filesRoot);
  const atMac = useApp((s) => !!s.desk.workspace_at_mac);
  const host = useApp((s) => s.connection.host || "the Mac");
  if (atMac) return <Elsewhere title={`A folder is open on ${host}`} text="Files opened there outside a project show only in that window. Choose a session to see it here." />;
  if (files) return <div class="flex min-h-0 flex-1 flex-col overflow-y-auto p-2">{cwd ? <Files root={cwd} /> : <Empty>This session's folder is not on {host}.</Empty>}</div>;
  if (!tab || tab.session !== session) return <Empty>{session ? "Opening…" : "No session is open."}</Empty>;
  return <TabBody key={tab.kind === "pi" || tab.kind === "claude" || tab.kind === "shell" ? "terminal" : tab.id} t={tab} />;
}

function TabBody({ t }: { t: TabRow }) {
  const client = useClient();
  const touch = useTouchTyping();
  const compact = useApp((s) => s.ui.profile === "compact");
  const live = useLive();
  const host = useApp((s) => machineName(t.machine)(s) || s.connection.host || "the Mac");
  if (TERMINAL.has(t.kind)) {
    const attachable = t.status === "running";
    return (
      <div class="flex min-h-0 flex-1 flex-col">
        {touch ? <TouchTerm tabId={t.id} attachable={attachable} /> : <div class="relative min-h-0 flex-1"><TermPane tabId={t.id} attachable={attachable} focused keyboard /></div>}
        {attachable ? null : <Exited t={t} />}
      </div>
    );
  }
  switch (t.kind) {
    case "editor":
      return compact ? <DocView target={{ tabId: t.id }} name={t.title} /> : <Editor link={client.docs} live={live} target={{ tabId: t.id }} title={t.title} tabTitle onSymbols={() => client.palette("@")} />;
    case "markdown": {
      // the view names no path to a browser; the state stream does
      const tabs: any[] = client.link.store.sections.get(`tabs:${t.session}`) ?? [];
      const path = tabs.find((x) => x.id === t.id)?.kind?.markdown_tab?.path;
      return path ? <DocView target={{ path }} name={path} /> : <Empty>This file is not here any more.</Empty>;
    }
    case "changes":
      return <Changes tab={t.id} />;
    case "atlas_view":
      return <div class="min-h-0 flex-1 overflow-y-auto"><Atlas /></div>;
    default:
      return <Elsewhere title={`Open on ${host}`} text={`This ${t.kind === "app" ? "app" : "browser tab"} runs in Deckhand's own window and does not show in a web browser.`} />;
  }
}

function Exited({ t }: { t: TabRow }) {
  const client = useClient();
  const agent = t.kind !== "shell";
  const main = useApp(mainTab(t.session));
  return (
    <div class="flex shrink-0 flex-wrap items-center gap-2 border-t border-default bg-panel p-2">
      <span class="min-w-0 flex-1 text-md text-secondary">{t.exit_message || (t.status === "not_started" ? "Not started yet." : "This tab's program ended.")}</span>
      {agent ? <Button intent="primary" icon="reload" busy={`restart:${t.id}`} onClick={() => void client.run({ type: "restart_session", session: t.session, tab_id: t.id }, { key: `restart:${t.id}` })}>Start again</Button> : null}
      {closable(t, main) ? <Button busy={`close:${t.id}`} onClick={() => void client.run({ type: "close_tab", tab_id: t.id }, { key: `close:${t.id}` })}>Close tab</Button> : null}
    </div>
  );
}

function Elsewhere({ title, text }: { title: string; text: string }) {
  return (
    <div class="grid min-h-0 flex-1 place-items-center p-6">
      <div class="flex max-w-sm flex-col gap-1 text-center" role="note">
        <strong class="text-lg">{title}</strong>
        <span class="text-md text-secondary">{text}</span>
      </div>
    </div>
  );
}
