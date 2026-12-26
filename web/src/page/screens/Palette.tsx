// The palette (⌘K): sessions, projects, jobs, and what the page can do. With @ first: the names in the file on the screen.

import { useEffect, useMemo, useRef, useState, type MutableRef } from "preact/hooks";
import type { Shown } from "../../net/core.ts";
import type { CommandName } from "../../net/protocol.ts";
import { THEMES } from "../../theme.gen.ts";
import { cx, Empty, FIELD } from "../../ui/kit.tsx";
import { PAGE_NAMES, PAGES } from "../app/Compact.tsx";
import { usePage, useShown, useUi } from "../app/context.ts";
import { Documents } from "../doc/documents.ts";
import { goesBy, placeOf, type Page } from "../store/page.ts";
import { canClose, CHATS, leader, machineName, projects, sessions, spaceName, spaceOf } from "../store/select.ts";

interface Item {
  readonly id: string;
  readonly title: string;
  readonly hint: string;
  readonly does: () => void;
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
  const add = (id: string, title: string, hint: string, needs: CommandName | null, does: () => void) => void ((!needs || page.core.can(needs)) && all.push({ id, title, hint, does }));
  for (const row of sessions(views)) add(row.session, row.title || "New session", spaceName(views, spaceOf(row)) || "Session", goesBy(null), () => page.toSession(row.session));
  add("next", "Next session that needs you", "Go", "session.next_needing_you", () => void page.toNextNeeding());
  add("new", "New session", "Go", "agent.start", () => page.opens("new"));
  if (session) {
    const { session: id } = session;
    add("shell", "New shell", "Session", "shell.open", () => void page.newShell(id));
    if (agent && isOff) add(`start ${id}`, "Start its agent again", "Session", "agent.resume", () => void page.resumesAgent(agent));
    if (agent && !isOff) add(`restart ${id}`, "Restart its agent", "Session", "agent.restart", () => void page.restarts(agent));
    if (canClose(views, session)) add(`close ${id}`, "Close session", "Session", "session.close", () => void page.closes({ session: id }));
  }
  for (const name of PAGE_NAMES) add(`page ${name}`, PAGES[name].title, "Go", null, () => page.toPage(name));
  add("settings", "Settings", "Go", null, () => page.opens("settings"));
  add("notices", "Notifications", "Go", null, () => page.opens("notices"));
  add(CHATS, "Chats", "Workspace", null, () => page.toPage("spaces", CHATS));
  for (const { project, name } of projects(views)) add(project, name, machineName(views, project) || "Workspace", "project.select", () => void page.looksInto(project));
  for (const { job, name } of views.jobs?.jobs ?? []) add(`job ${job}`, name, "Job", null, () => page.toPage("jobs", null, job));
  for (const [value, { label }] of Object.entries(THEMES)) add(`theme ${value}`, `Theme: ${label}`, "Appearance", "setting.set", () => void page.run("setting.set", { setting: { name: "theme", value } }));
  for (const value of ["light", "dark", "system"] as const) add(`mode ${value}`, `Appearance: ${value}`, "Appearance", "setting.set", () => void page.run("setting.set", { setting: { name: "appearance", value } }));
  return all;
}
/** Of the file in the tab on the screen. */
function namesOf(page: Page, { views }: Shown): Item[] {
  const tab = placeOf(page.ui.getState(), views)?.tab;
  if (views.tabs?.[tab!]?.shows.kind !== "doc") return [];
  const goes = (line: number) => () => void (Documents.get(page.core).does(tab!, { line }) || page.says("This file isn't open in an editor here.", true));
  return (views.file_tree?.outline ?? []).map(({ name, kind, line }, n) => ({ id: `${tab} ${n} ${name} ${line}`, title: name, hint: `${kind} · ${line}`, does: goes(line) }));
}

/** What was picked is done once the palette is gone: until then nothing under it takes the keyboard. */
export function Palette() {
  const isOpen = useUi((it) => it.palette !== null), after = useRef<() => void>();
  useEffect(() => {
    if (isOpen) return;
    const does = after.current;
    after.current = undefined;
    does?.();
  }, [isOpen]);
  return isOpen ? <Open after={after} /> : null;
}
function Open({ after }: { after: MutableRef<(() => void) | undefined> }) {
  const page = usePage(), shown = useShown((it) => it), query = useUi((it) => it.palette ?? ""), isNames = query.startsWith("@"), text = isNames ? query.slice(1) : query;
  const found = useMemo(() => {
    const all = (isNames ? namesOf : itemsOf)(page, shown).flatMap((it) => { const score = fits(text, `${it.title} ${it.hint}`); return score === null ? [] : [{ it, score }]; });
    return (text.trim() ? all.sort((a, b) => a.score - b.score) : all).map(({ it }) => it);
  }, [page, shown, query]);
  const items = found.slice(0, SHOWN), field = useRef<HTMLInputElement>(null), list = useRef<HTMLDivElement>(null);
  // (it is the item that is marked and not its place: the list can move, and Enter then does nothing for one that has gone)
  const [marked, marks] = useState<{ readonly query: string; readonly id: string | undefined } | null>(null), of = marked?.query === query ? marked : { query, id: items[0]?.id }, on = items.findIndex((it) => it.id === of.id);
  useEffect(() => { if (of !== marked) marks(of); });
  useEffect(() => {
    const had = document.activeElement as HTMLElement | null;
    after.current = () => had?.focus?.();
    field.current?.focus();
  }, []);
  useEffect(() => list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" }), [on]);
  const closes = () => page.seeks(null);
  const picks = (it: Item | undefined) => {
    if (!it) return;
    const back = after.current;
    after.current = () => (back?.(), it.does());
    closes();
  };
  const to = (at: number) => marks({ query, id: items[Math.max(0, Math.min(items.length - 1, at))]?.id });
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
            <button key={it.id} id={`palette-${n}`} type="button" role="option" tabIndex={-1} aria-selected={n === on} onClick={() => picks(it)} class={cx("flex min-h-11 w-full min-w-11 cursor-pointer items-center gap-3 rounded-md px-3 text-left hover:bg-hover fine:min-h-8", n === on && "bg-selected")}>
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
