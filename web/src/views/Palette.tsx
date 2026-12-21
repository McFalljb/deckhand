// The command palette (⌘K): sessions, workspaces, jobs, what the page can do, and the open session's
// files. A query starting with @ lists the symbols of the file on screen.

import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { useClient } from "../app/ctx.ts";
import type { Client } from "../net/client.ts";
import { useApp } from "../store/hooks.ts";
import { currentSession, currentTab, filesRoot, machineName, pickable, projectName, sessionRow } from "../store/select.ts";
import type { Drawer, Page, State } from "../store/types.ts";
import { THEMES } from "../theme.gen.ts";
import { cx, Empty, FIELD } from "../ui/kit.tsx";
import { editorPalette } from "./Editor.tsx";

export interface Item {
  id: string;
  title: string;
  hint: string;
  run: () => void;
}

// Every word of the query is in the text; an earlier first word is better.
export function match(query: string, text: string): number {
  const hay = text.toLowerCase();
  let score = 0;
  for (const w of query.toLowerCase().split(/\s+/).filter(Boolean)) {
    const at = hay.indexOf(w);
    if (at < 0) return -1;
    score += at === 0 || /[\s/·_-]/.test(hay[at - 1]) ? 0 : 1;
    score += at / 1000;
  }
  return score;
}

export function paletteItems(s: State, client: Client): Item[] {
  const out: Item[] = [];
  const add = (id: string, title: string, hint: string, run: () => void, needs = "") => {
    if (!needs || client.can(needs)) out.push({ id, title, hint, run });
  };
  for (const x of s.sessions.open ?? []) if (!x.home) add(`s${x.id}`, x.title || "New session", projectName(x.project)(s) || "Session", () => client.focusSession(x.id));
  const session = currentSession(s);
  const row = sessionRow(session)(s);
  add("next", "Next session that needs you", "Go", () => void client.open({ type: "next_needing_you" }), "next_needing_you");
  add("new", "New session", "Go", () => client.drawer("new"));
  if (row) {
    add("shell", "New shell", "Session", () => void client.open({ type: "new_shell_tab", session }), "new_shell_tab");
    if (row.machine === 0) {
      add("changes", "Show changes", "Session", () => void client.open({ type: "changes_open", session }), "changes_open");
      add("files", "Browse files", "Session", () => (client.show(), client.files(true)));
    }
    add("restart", "Restart its agent", "Session", () => void client.run({ type: "restart_session", session }), "restart_session");
    if (!row.home) add("close", "Close session", "Session", () => void client.run({ type: "close_session", session }), "close_session");
  }
  for (const [page, title] of [["now", "Now"], ["spaces", "Spaces"], ["atlas", "Atlas"], ["jobs", "Jobs"]] as [Page, string][]) add(`p${page}`, title, "Go", () => client.page(page));
  for (const [d, title] of [["settings", "Settings"], ["notices", "Notifications"]] as [Drawer, string][]) add(`d${d}`, title, "Go", () => client.drawer(d));
  for (const p of s.workspaces.items ?? []) if (pickable(p)) add(`w${p.id}`, p.display, machineName(p.machine)(s) || "Workspace", () => client.space(p.id));
  for (const j of s.jobs.items ?? []) add(`j${j.id}`, j.name, "Job", () => client.job(j.id));
  for (const [name, t] of Object.entries(THEMES)) add(`t${name}`, `Theme: ${t.label}`, "Appearance", () => void client.run({ type: "set_theme", name }), "set_theme");
  for (const mode of ["light", "dark", "system"]) add(`m${mode}`, `Appearance: ${mode}`, "Appearance", () => void client.run({ type: "set_appearance", mode }), "set_appearance");
  return out;
}

const SHOWN = 60;
export function Palette() {
  const client = useClient();
  const state = useApp((s) => s);
  const [query, setQuery] = useState(state.ui.palette ?? "");
  const [at, setAt] = useState(0);
  const [files, setFiles] = useState<{ query: string; of: string; root: string; paths: string[] }>({ query: "", of: "", root: "", paths: [] });
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const close = () => client.palette(null);
  const symbols = query.startsWith("@");
  const text = symbols ? query.slice(1) : query;
  const root = filesRoot(state);

  useEffect(() => {
    const had = document.activeElement as HTMLElement | null;
    input.current?.focus();
    return () => had?.focus?.();
  }, []);
  // the session's files, once typing rests; a list still being made is asked for again
  useEffect(() => {
    if (symbols || !root || text.trim().length < 2) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    const ask = async (tries: number) => {
      const r = await client.run({ type: "find_files", root, query: text.trim(), limit: 30 }, { quiet: true });
      if (!live) return;
      if (r.data?.loading && tries > 0) timer = setTimeout(() => void ask(tries - 1), 400);
      else setFiles({ query: text, of: root, root: String(r.data?.root ?? root), paths: r.data?.paths ?? [] });
    };
    timer = setTimeout(() => void ask(10), 120);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [text, root, symbols]);

  const items = useMemo((): Item[] => {
    if (symbols) {
      const tab = currentTab(state);
      return (state.files.outline_symbols ?? []).map((x, i) => ({ id: `y${i}`, title: x.name, hint: `${x.kind} · ${x.line}`, run: () => void editorPalette("goto_symbol", tab, 0, x.line) }));
    }
    const found = files.query === text && files.of === root ? files.paths : [];
    return [
      ...paletteItems(state, client),
      ...found.map((p) => ({ id: `f${p}`, title: p, hint: "File", run: () => void client.open({ type: "show_file", path: `${files.root}/${p}` }) })),
    ];
  }, [state, files, symbols, text, root]);
  const shown = useMemo(
    () => items.map((x) => [match(text, `${x.title} ${x.hint}`), x] as const).filter(([n]) => n >= 0).sort((a, b) => (text ? a[0] - b[0] : 0)).slice(0, SHOWN).map(([, x]) => x),
    [items, text],
  );
  const on = Math.min(at, Math.max(0, shown.length - 1));
  useEffect(() => {
    list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [on]);
  const pick = (x: Item | undefined) => {
    if (!x) return;
    close();
    x.run();
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.isComposing) return;
    if (e.key === "ArrowDown") setAt(Math.min(on + 1, shown.length - 1));
    else if (e.key === "ArrowUp") setAt(Math.max(on - 1, 0));
    else if (e.key === "Enter") pick(shown[on]);
    else if (e.key === "Escape") close();
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  return (
    <div class="fixed inset-0 z-40 flex items-start justify-center bg-overlay p-3 pt-[12vh]" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div role="dialog" aria-modal="true" aria-label="Command palette" class="flex max-h-[70vh] w-full max-w-xl flex-col gap-1 rounded-lg border border-default bg-elevated p-2 shadow-high" onKeyDown={onKey}>
        <input
          ref={input}
          class={FIELD}
          role="combobox"
          aria-expanded="true"
          aria-controls="palette-list"
          aria-activedescendant={shown.length ? `palette-${on}` : undefined}
          aria-label="Search sessions, files and commands"
          placeholder={symbols ? "Go to symbol…" : "Search sessions, files and commands…"}
          value={query}
          onInput={(e) => (setQuery(e.currentTarget.value), setAt(0))}
        />
        <div ref={list} id="palette-list" role="listbox" aria-label="Results" class="min-h-0 overflow-y-auto">
          {shown.map((x, i) => (
            <button key={x.id} id={`palette-${i}`} type="button" role="option" tabIndex={-1} aria-selected={i === on} onClick={() => pick(x)} class={cx("flex min-h-11 w-full min-w-11 cursor-pointer items-center gap-3 rounded-md px-3 text-left hover:bg-hover fine:min-h-8", i === on && "bg-selected")}>
              <span class="min-w-0 flex-1 truncate text-md">{x.title}</span>
              <span class="shrink-0 text-sm text-muted">{x.hint}</span>
            </button>
          ))}
          {shown.length ? null : <Empty>Nothing matches.</Empty>}
        </div>
      </div>
    </div>
  );
}
