// Project files: tree, checkout root, ignored-files toggle, filter, Find a file, Find in files,
// file preview, file actions, and recoverable unsaved documents.

import { useEffect, useRef, useState } from "preact/hooks";
import type { FileArg, FileFindReply, FileRow, GitState, SessionId } from "../../net/protocol.ts";
import { Icon } from "../../app/icons.tsx";
import { Badge, Button, Chip, cx, Empty, FIELD, Row, Section, TAP, type Tone } from "../../ui/kit.tsx";
import { usePage, usePlace, useViews } from "../app/context.ts";
import { FileToRead } from "../doc/Document.tsx";
import { keyOf } from "../store/page.ts";
import { useMayEver } from "../use.ts";
import { named, words } from "../words.ts";
import { FileActionBar, joinPath, Recoverable, relOf, visibleSelection } from "./FileActions.tsx";
import { May, Press } from "./look.tsx";

type FilesMode = "tree" | "find" | "search";

const GIT: { readonly [G in GitState]: readonly [string, Tone] | null } = {
  clean: null,
  modified: ["M", "info"],
  added: ["A", "success"],
  deleted: ["D", "danger"],
  renamed: ["R", "info"],
  untracked: ["U", "success"],
  ignored: ["Ignored", "plain"],
  conflicted: ["!", "warning"],
};

const FIND_TRIES = 8;
const FIND_POLL_MS = 500;

export function Files() {
  const page = usePage(), { core } = page, place = usePlace();
  const ft = useViews((views) => views.file_tree);
  const activeTab = useViews((views) => views.tabs?.[place?.tab!]);
  const session = place?.session;

  const [mode, setMode] = useState<FilesMode>("tree");
  const [selected, setSelected] = useState<readonly FileArg[]>([]);
  const [preview, setPreview] = useState<FileArg | null>(null);
  // (A new browser inherits open folders and hide_ignored from the core, never search/filter text)
  const [filterText, setFilterText] = useState("");
  const [searchText, setSearchText] = useState("");
  const [searchedOnce, setSearchedOnce] = useState(false);

  const mayFind = useMayEver(core, "file.find");
  const maySearch = useMayEver(core, "file.search");
  const mayOpen = useMayEver(core, "file.open");
  const mayRead = useMayEver(core, "doc.open");
  const mayExpand = useMayEver(core, "file_tree.expand");
  const mayCollapse = useMayEver(core, "file_tree.collapse_all");
  const mayReveal = useMayEver(core, "file_tree.reveal");
  const maySetRoot = useMayEver(core, "file_tree.set_root");
  const mayFilter = useMayEver(core, "file_tree.filter");
  const mayIgnored = useMayEver(core, "file_tree.hide_ignored");
  const mayPage = useMayEver(core, "file_tree.page");

  const root = ft?.root;
  useEffect(() => {
    setSelected([]);
    setPreview(null);
    setSearchedOnce(false);
  }, [root]);

  if (preview && ft) {
    return (
      <div class="flex min-h-0 flex-1 flex-col gap-2">
        <div class="flex flex-wrap items-center gap-1 border-b border-subtle px-1 pb-2">
          <Button intent="ghost" icon="back" label="Back to files" onClick={() => setPreview(null)} />
          <span class="min-w-0 flex-1 truncate text-md font-semibold">{relOf(ft.root, preview)}</span>
          <Button key={JSON.stringify(["copy-preview-rel", ft.root, preview])} onClick={() => page.asks({ is: "copy", text: relOf(ft.root, preview) })}>Copy relative path</Button>
          {mayOpen ? (
            <Press
              key={keyOf(["run", "file.open", { path: preview, ...(session ? { session } : {}) }])}
              command="file.open"
              intent="primary"
              does={() => page.run("file.open", { path: preview, ...(session ? { session } : {}) })}
            >
              Open in a tab
            </Press>
          ) : null}
        </div>
        <FileToRead core={core} path={preview} />
      </div>
    );
  }

  const effective = ft ? visibleSelection(selected, ft.tree.rows) : [];
  const toggleSelected = (path: FileArg) => {
    const next = effective.includes(path) ? effective.filter((p) => p !== path) : [...effective, path];
    setSelected(next);
  };
  const openFile = (path: FileArg, line?: number) =>
    page.run("file.open", { path, ...(line ? { line } : {}), ...(session ? { session } : {}) });

  const shownMode: FilesMode = (mode === "find" && mayFind) || (mode === "search" && maySearch) ? mode : "tree";
  const hasDocTab = activeTab?.shows.kind === "doc";

  return (
    <div class="flex min-h-0 flex-1 flex-col gap-3">
      <Recoverable />
      {!ft ? (
        <Empty>Nothing is known of the files yet.</Empty>
      ) : (
        <>
          <div class="flex flex-wrap items-center gap-2 px-2">
            <span class="min-w-0 flex-1 truncate text-sm font-semibold text-secondary">{named(ft.root) || ft.root}</span>
            {mayIgnored ? (
              <Press
                key={keyOf(["run", "file_tree.hide_ignored", { hide: !ft.hide_ignored }])}
                command="file_tree.hide_ignored"
                does={() => page.run("file_tree.hide_ignored", { hide: !ft.hide_ignored })}
              >
                {ft.hide_ignored ? "Show ignored" : "Hide ignored"}
              </Press>
            ) : null}
            {mayCollapse && ft.expanded.length > 0 ? (
              <Press
                key={keyOf(["run", "file_tree.collapse_all", { root: ft.root }])}
                command="file_tree.collapse_all"
                does={() => page.run("file_tree.collapse_all", { root: ft.root })}
              >
                Collapse all
              </Press>
            ) : null}
            {mayReveal && hasDocTab && place?.tab ? (
              <Press
                key={keyOf(["run", "file_tree.reveal", { tab: place.tab }])}
                command="file_tree.reveal"
                does={() => page.run("file_tree.reveal", { tab: place.tab! })}
              >
                Reveal active
              </Press>
            ) : null}
          </div>

          {ft.checkouts.length > 1 && maySetRoot ? (
            <div class="flex flex-wrap gap-1 px-2" role="group" aria-label="Files checkout">
              {ft.checkouts.map((wt) => {
                const isHere = wt.path === ft.root;
                const label = wt.git?.branch || named(wt.path);
                return (
                  <Press
                    key={keyOf(["run", "file_tree.set_root", { path: wt.path }])}
                    command="file_tree.set_root"
                    intent={isHere ? "primary" : "plain"}
                    disabled={isHere}
                    does={() => page.run("file_tree.set_root", { path: wt.path })}
                  >
                    {label}
                  </Press>
                );
              })}
            </div>
          ) : null}

          <div class="flex flex-wrap gap-1 px-2" role="group" aria-label="Files view">
            <Chip on={shownMode === "tree"} onClick={() => setMode("tree")}>Files</Chip>
            {mayFind ? <Chip on={shownMode === "find"} onClick={() => setMode("find")}>Find file</Chip> : null}
            {maySearch ? <Chip on={shownMode === "search"} onClick={() => setMode("search")}>Find in files</Chip> : null}
          </div>

          {shownMode === "find" ? (
            <FindFile key={ft.root} root={ft.root} session={session} mayRead={mayRead} onPreview={setPreview} onOpen={openFile} />
          ) : shownMode === "search" ? (
            <SearchInFiles
              root={ft.root}
              search={searchedOnce ? ft.search : undefined}
              text={searchText}
              onText={setSearchText}
              onSearch={async (text) => {
                setSearchedOnce(true);
                await page.run("file.search", { text });
              }}
              onOpen={openFile}
            />
          ) : (
            <>
              {mayFilter ? (
                <form
                  class="flex gap-2 px-1"
                  role="search"
                  onSubmit={(e) => (e.preventDefault(), void page.run("file_tree.filter", { text: filterText }))}
                >
                  <input
                    class={FIELD}
                    type="search"
                    aria-label="Filter files"
                    placeholder="Filter files…"
                    value={filterText}
                    onInput={(e) => setFilterText(e.currentTarget.value)}
                  />
                  <Press
                    key={keyOf(["run", "file_tree.filter", { text: filterText }])}
                    command="file_tree.filter"
                    icon="search"
                    label="Apply file filter"
                    does={() => page.run("file_tree.filter", { text: filterText })}
                  />
                </form>
              ) : null}

              <FileActionBar key={ft.root} root={ft.root} tree={ft.tree} session={session} selected={effective} onSelect={setSelected} />

              <div class="flex min-h-0 flex-1 flex-col overflow-y-auto">
                {ft.tree.problem ? <Empty>{ft.tree.problem}</Empty> : null}
                {ft.tree.loading && !ft.tree.rows.length ? <Empty>Reading…</Empty> : null}
                {!ft.tree.loading && !ft.tree.problem && !ft.tree.rows.length ? <Empty>{ft.filter ? "No files match." : "This folder is empty."}</Empty> : null}
                {ft.tree.rows.map((row, idx) => (
                  <TreeRow
                    key={row.path ?? `unaddressable:${idx}:${row.name}`}
                    row={row}
                    isSelected={row.path !== undefined && effective.includes(row.path)}
                    mayExpand={mayExpand}
                    mayOpen={mayOpen}
                    mayRead={mayRead}
                    session={session}
                    onToggleSelect={() => row.path && toggleSelected(row.path)}
                    onPreview={() => row.path && setPreview(row.path)}
                  />
                ))}
                {ft.tree.more ? <Empty>{ft.tree.more} more items not shown.</Empty> : null}
              </div>

              {ft.tree.pages > 1 && mayPage ? (
                <div class="flex items-center justify-between gap-2 border-t border-subtle px-2 pt-2">
                  <Press
                    key={keyOf(["run", "file_tree.page", { page: Math.max(0, ft.page - 1) }])}
                    command="file_tree.page"
                    disabled={ft.page <= 0}
                    does={() => page.run("file_tree.page", { page: Math.max(0, ft.page - 1) })}
                  >
                    Previous page
                  </Press>
                  <span class="text-sm text-muted">Page {ft.page + 1} of {ft.tree.pages}</span>
                  <Press
                    key={keyOf(["run", "file_tree.page", { page: ft.page + 1 }])}
                    command="file_tree.page"
                    disabled={ft.page + 1 >= ft.tree.pages}
                    does={() => page.run("file_tree.page", { page: ft.page + 1 })}
                  >
                    Next page
                  </Press>
                </div>
              ) : null}
            </>
          )}
        </>
      )}
    </div>
  );
}

function TreeRow(props: {
  readonly row: FileRow;
  readonly isSelected: boolean;
  readonly mayExpand: boolean;
  readonly mayOpen: boolean;
  readonly mayRead: boolean;
  readonly session?: SessionId;
  readonly onToggleSelect: () => void;
  readonly onPreview: () => void;
}) {
  const page = usePage(), { row } = props;
  const git = row.git ? GIT[row.git] : null;
  const sub = [row.problem, row.more ? `${row.more} more not shown` : ""].filter(Boolean).join(" · ");
  const end = git ? <Badge tone={git[1]}>{git[0]}</Badge> : null;

  return (
    <div class="flex items-center gap-1" style={{ paddingLeft: `${Math.min(row.depth, 8) * 12}px` }}>
      {row.path ? (
        <button
          type="button"
          role="checkbox"
          aria-checked={props.isSelected}
          aria-label={`Select ${row.name}`}
          class={cx(TAP, "flex shrink-0 cursor-pointer items-center justify-center rounded-md text-secondary hover:bg-hover", props.isSelected && "bg-selected text-primary")}
          onClick={props.onToggleSelect}
        >
          {props.isSelected ? "✓" : "○"}
        </button>
      ) : null}
      <div class="min-w-0 flex-1">
        {row.kind === "folder" && row.path && props.mayExpand ? (
          <Row
            key={keyOf(["run", "file_tree.expand", { path: row.path, expanded: !row.expanded }])}
            lead={<Icon name="folder" class="text-muted" />}
            title={row.name}
            sub={sub || (row.expanded ? "Expanded" : undefined)}
            end={end}
            onClick={() => void page.run("file_tree.expand", { path: row.path!, expanded: !row.expanded })}
          />
        ) : row.kind === "file" && row.path && props.mayRead ? (
          <Row
            key={JSON.stringify(["preview", row.path])}
            lead={<Icon name="file" class="text-muted" />}
            title={row.name}
            sub={sub || undefined}
            end={end}
            onClick={props.onPreview}
          />
        ) : (
          <Row
            lead={<Icon name={row.kind === "folder" ? "folder" : "file"} class="text-muted" />}
            title={row.name}
            sub={sub || (!row.path ? "Not addressable" : undefined)}
            end={end}
          />
        )}
      </div>
      {row.kind === "file" && row.path && props.mayOpen ? (
        <Press
          key={keyOf(["run", "file.open", { path: row.path, ...(props.session ? { session: props.session } : {}) }])}
          command="file.open"
          intent="ghost"
          label={`Open ${row.name}`}
          does={() => page.run("file.open", { path: row.path!, ...(props.session ? { session: props.session } : {}) })}
        >
          Open
        </Press>
      ) : null}
    </div>
  );
}

function FindFile(props: {
  readonly root: FileArg;
  readonly session?: SessionId;
  readonly mayRead: boolean;
  readonly onPreview: (path: FileArg) => void;
  readonly onOpen: (path: FileArg) => Promise<unknown>;
}) {
  const page = usePage(), { core } = page, mayOpen = useMayEver(core, "file.open");
  const [query, setQuery] = useState("");
  const [state, setState] = useState<{ readonly loading: boolean; readonly reply: FileFindReply | null; readonly error: string | null }>({ loading: false, reply: null, error: null });
  const runNo = useRef(0), timer = useRef<number>(), rootRef = useRef(props.root);
  rootRef.current = props.root;

  useEffect(() => {
    runNo.current++;
    window.clearTimeout(timer.current);
    setState({ loading: false, reply: null, error: null });
    return () => {
      runNo.current++;
      window.clearTimeout(timer.current);
    };
  }, [props.root]);

  const search = async (q: string, openBest: boolean, tries = FIND_TRIES, id = ++runNo.current) => {
    window.clearTimeout(timer.current);
    const searchRoot = props.root;
    const trimmed = q.trim();
    if (!trimmed) return setState({ loading: false, reply: null, error: null });
    setState((cur) => ({ ...cur, loading: true, error: null }));
    const ended = await core.run("file.find", { query: trimmed, root: searchRoot });
    if (runNo.current !== id || rootRef.current !== searchRoot) return;
    if (ended.end !== "ok") return setState({ loading: false, reply: null, error: words(ended) ?? "Couldn't search files." });
    if (ended.reply.root !== searchRoot) return;
    setState({ loading: ended.reply.loading, reply: ended.reply, error: null });
    if (ended.reply.loading && tries > 0) {
      timer.current = window.setTimeout(() => void search(trimmed, openBest, tries - 1, id), FIND_POLL_MS);
    } else if (openBest && ended.reply.paths[0]) {
      const best = joinPath(ended.reply.root, ended.reply.paths[0]);
      if (mayOpen) await props.onOpen(best);
      else if (props.mayRead) props.onPreview(best);
    }
  };

  return (
    <div class="flex flex-col gap-2 px-1">
      <form class="flex gap-2" role="search" onSubmit={(e) => (e.preventDefault(), void search(query, true))}>
        <input class={FIELD} type="search" aria-label="Find a file" placeholder="Find a file by name…" value={query} onInput={(e) => setQuery(e.currentTarget.value)} />
        <Press key={keyOf(["run", "file.find", { query: query.trim(), root: props.root }])} command="file.find" icon="search" label="Search files by name" does={() => search(query, false)} />
      </form>
      {state.error ? <Empty>{state.error}</Empty> : null}
      {state.loading ? <Empty>Searching…</Empty> : null}
      {state.reply?.problem ? <Empty>{state.reply.problem}</Empty> : null}
      {state.reply && !state.loading && !state.reply.paths.length && !state.reply.problem ? <Empty>No files match.</Empty> : null}
      {state.reply?.paths.map((rel) => {
        const full = joinPath(state.reply!.root, rel);
        return (
          <div key={full} class="flex items-center gap-1">
            <div class="min-w-0 flex-1">
              <Row title={rel} onClick={props.mayRead ? () => props.onPreview(full) : undefined} />
            </div>
            {mayOpen ? (
              <Press key={keyOf(["run", "file.open", { path: full, ...(props.session ? { session: props.session } : {}) }])} command="file.open" intent="ghost" label={`Open ${rel}`} does={() => props.onOpen(full)}>Open</Press>
            ) : null}
          </div>
        );
      })}
      {state.reply?.more ? <Empty>{state.reply.more} more matches not shown.</Empty> : null}
    </div>
  );
}

function SearchInFiles(props: {
  readonly root: FileArg;
  readonly search: { readonly text: string; readonly loading: boolean; readonly hits: readonly { readonly path: string; readonly line: number; readonly text: string }[]; readonly more: number; readonly problem?: string } | undefined;
  readonly text: string;
  readonly onText: (text: string) => void;
  readonly onSearch: (text: string) => Promise<void>;
  readonly onOpen: (path: FileArg, line?: number) => Promise<unknown>;
}) {
  const mayOpen = useMayEver(usePage().core, "file.open");
  const s = props.search;
  return (
    <div class="flex flex-col gap-2 px-1">
      <form class="flex gap-2" role="search" onSubmit={(e) => (e.preventDefault(), void props.onSearch(props.text))}>
        <input class={FIELD} type="search" aria-label="Find in files" placeholder="Search text in files…" value={props.text} onInput={(e) => props.onText(e.currentTarget.value)} />
        <Press key={keyOf(["run", "file.search", { text: props.text }])} command="file.search" icon="search" label="Run search in files" does={() => props.onSearch(props.text)} />
      </form>
      <May command="file.search">
        {!s ? <Empty>Enter text to search in files.</Empty> : (
          <Section title={`Matches for “${s.text}”`} count={s.hits.length}>
            {s.problem ? <Empty>{s.problem}</Empty> : null}
            {s.loading ? <Empty>Searching…</Empty> : null}
            {!s.loading && !s.problem && !s.hits.length ? <Empty>Nothing matches.</Empty> : null}
            {s.hits.map((hit, idx) => {
              const full = joinPath(props.root, hit.path);
              return (
                <Row
                  key={`${hit.path}:${hit.line}:${idx}`}
                  title={`${hit.path}:${hit.line}`}
                  sub={hit.text.trim()}
                  onClick={mayOpen ? () => void props.onOpen(full, hit.line) : undefined}
                />
              );
            })}
            {s.more ? <Empty>{s.more} more matches not shown.</Empty> : null}
          </Section>
        )}
      </May>
    </div>
  );
}
