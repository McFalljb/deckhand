// The palette (⌘K): sessions, projects, jobs, and what the page can do. With @ first: the names in the file on the screen.

import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import type { Shown } from "../../net/core.ts";
import type { CommandName } from "../../net/protocol.ts";
import { cx, Empty, FIELD } from "../../ui/kit.tsx";
import { PAGE_NAMES, PAGES } from "../app/Compact.tsx";
import { usePage, useShown, useUi } from "../app/context.ts";
import { goesBy, keyOf, placeOf, type Act, type Page } from "../store/page.ts";
import { activePlugins, canClose, CHATS, jobsHere, leader, machineIn, machineName, projects, sessions, spaceName, spaceOf } from "../store/select.ts";
import { LOOKS, MODES } from "./Settings.tsx";

interface Item {
  readonly act: Act;
  readonly title: string;
  readonly hint: string;
}
const SHOWN = 60;

/** How well it fits. Every word is in it, and one that begins a word there is better, as is one further to the front. */
function fits(query: string, text: string): number | null {
  const all = text.toLowerCase();
  let score = 0;
  for (const word of query.toLowerCase().split(/\s+/).filter(Boolean)) {
    const at = all.indexOf(word);
    if (at < 0) return null;
    score += (at === 0 || /[\s/·_-]/.test(all[at - 1]) ? 0 : 1) + at / 1000;
  }
  return score;
}

function itemsOf(page: Page, { views }: Shown): Item[] {
  const all: Item[] = [], { session: id } = placeOf(page.ui.getState(), views) ?? {}, session = views.sessions?.[id!], { agent, isOff } = leader(views, session);
  const add = (title: string, hint: string, needs: CommandName | null, ...act: Act) => void ((!needs || page.core.can(needs)) && all.push({ act, title, hint }));
  for (const row of sessions(views)) add(row.title || "New session", spaceName(views, spaceOf(row)) || "Session", goesBy(null), "toSession", row.session);
  add("Next session that needs you", "Go", "session.next_needing_you", "toNextNeeding");
  add("New session", "Go", "agent.start", "opens", "new");
  if (session) {
    add("New shell", "Session", "shell.open", "newShell", session.session);
    if (agent && isOff) add("Start its agent again", "Session", "agent.resume", "resumesAgent", agent);
    if (agent && !isOff) add("Restart its agent", "Session", "agent.restart", "restarts", agent);
    if (canClose(views, session)) add("Close session", "Session", "session.close", "closes", { session: session.session });
  }
  for (const name of PAGE_NAMES) add(PAGES[name].title, "Go", null, "toPage", name);
  add("Settings", "Go", null, "opens", "settings");
  add("Plugins", "Go", null, "opens", "plugins");
  add("Services", "Go", null, "opens", "services");
  for (const { about, shown } of activePlugins(views)) for (const { id: action, title } of shown.actions) {
    const same = id && machineIn(about.plugin) === machineIn(id) ? id : undefined;
    add(title, about.name, "plugin.action", "plugin", { plugin: about.plugin, package: about.package, action, ...(same ? { session: same } : {}) });
  }
  add("Notifications", "Go", null, "opens", "notices");
  add("Chats", "Workspace", null, "toPage", "spaces", CHATS);
  for (const { project, name } of projects(views)) add(name, machineName(views, project) || "Workspace", "project.select", "looksInto", project);
  for (const { job, name } of jobsHere(views)) add(name, "Job", null, "toPage", "jobs", null, job);
  for (const [value, label] of LOOKS) add(`Theme: ${label}`, "Appearance", "setting.set", "run", "setting.set", { setting: { name: "theme", value } });
  for (const value of MODES) add(`Appearance: ${value}`, "Appearance", "setting.set", "run", "setting.set", { setting: { name: "appearance", value } });
  return all;
}
/** Of the file in the tab on the screen. */
function namesOf(page: Page, { views }: Shown): Item[] {
  const tab = placeOf(page.ui.getState(), views)?.tab;
  if (views.tabs?.[tab!]?.shows.kind !== "doc") return [];
  return (views.file_tree?.outline ?? []).map(({ name, kind, line }) => ({ act: ["toLine", tab!, line, name], title: name, hint: `${kind} · ${line}` }));
}

export const Palette = () => (useUi((it) => it.palette !== null) ? <Open /> : null);
function Open() {
  const page = usePage(), shown = useShown((it) => it), query = useUi((it) => it.palette ?? ""), isNames = query.startsWith("@"), text = isNames ? query.slice(1) : query;
  const found = useMemo(() => {
    const all = (isNames ? namesOf : itemsOf)(page, shown).flatMap((it) => { const score = fits(text, `${it.title} ${it.hint}`); return score === null ? [] : [{ it, score }]; });
    return (text.trim() ? all.sort((a, b) => a.score - b.score) : all).map(({ it }) => it);
  }, [page, shown, query]);
  const items = found.slice(0, SHOWN), field = useRef<HTMLInputElement>(null), list = useRef<HTMLDivElement>(null), picked = useRef<Act>();
  // (what is marked is what Enter would do, not its place: if nothing here does that any more, it does nothing)
  const [marked, marks] = useState<{ readonly query: string; readonly key: string | undefined } | null>(null), of = marked?.query === query ? marked : { query, key: items[0] && keyOf(items[0].act) }, on = items.findIndex((it) => keyOf(it.act) === of.key);
  useEffect(() => { if (of !== marked) marks(of); });
  // (only once this is gone can what lies under it take the keyboard, so what was picked is done then)
  useEffect(() => {
    const had = document.activeElement as HTMLElement | null;
    field.current?.focus();
    return () => {
      had?.focus?.();
      if (picked.current) page.does(picked.current);
    };
  }, []);
  useEffect(() => list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" }), [on]);
  const closes = () => page.seeks(null);
  const picks = (it: Item | undefined) => it && ((picked.current = it.act), closes());
  const to = (at: number) => { const it = items[Math.max(0, Math.min(items.length - 1, at))]; marks({ query, key: it && keyOf(it.act) }); };
  const key = (event: KeyboardEvent) => {
    const does = { ArrowDown: () => to(on + 1), ArrowUp: () => to(on - 1), Enter: () => picks(items[on]), Escape: closes }[event.key];
    if (event.isComposing || !does) return;
    event.preventDefault();
    event.stopPropagation();
    does();
  };
  return (
    <div class="fixed inset-0 z-40 flex items-start justify-center bg-overlay p-3 pt-[12vh]" onMouseDown={(event) => event.target === event.currentTarget && closes()}>
      <div role="dialog" aria-modal="true" aria-label="Command palette" class="flex max-h-[70vh] w-full max-w-xl flex-col gap-1 rounded-lg border border-default bg-elevated p-2 shadow-high" onKeyDown={key}>
        <input
          ref={field} class={FIELD} role="combobox" aria-expanded="true" aria-controls="palette-list" aria-activedescendant={on < 0 ? undefined : `palette-${on}`} aria-label="Search sessions and commands"
          placeholder={isNames ? "Go to symbol…" : "Search sessions and commands…"} value={query} onInput={(event) => page.seeks(event.currentTarget.value)}
        />
        <div ref={list} id="palette-list" role="listbox" aria-label="Results" class="min-h-0 overflow-y-auto">
          {items.map((it, n) => (
            <button key={keyOf(it.act)} id={`palette-${n}`} type="button" role="option" tabIndex={-1} aria-selected={n === on} onClick={() => picks(it)} class={cx("flex min-h-11 w-full min-w-11 cursor-pointer items-center gap-3 rounded-md px-3 text-left hover:bg-hover fine:min-h-8", n === on && "bg-selected")}>
              <span class="min-w-0 flex-1 truncate text-md">{it.title}</span>
              <span class="shrink-0 text-sm text-muted">{it.hint}</span>
            </button>
          ))}
          {items.length ? null : <Empty>{!isNames || text ? "Nothing matches." : shown.views.file_tree ? "No names are known in the file on the screen." : "Nothing is known of the files yet."}</Empty>}
          {found.length > SHOWN ? <Empty>{found.length - SHOWN} more: type to find them.</Empty> : null}
        </div>
      </div>
    </div>
  );
}
