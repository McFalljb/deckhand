// Atlas: its conversation, what it proposes, what is remembered (with pagination, note reading/editing,
// adding notes, rebuilding index), instructions, skills, and what agents changed, with Undo.
// Proposals are only to be read here: the user agrees to them at the machine itself.

import { useEffect, useRef, useState } from "preact/hooks";
import type { AtlasView, Caller, LedgerRow, LedgerState, MemoryHit, MemoryOpenReply, MemoryRef, MemorySearch, NoteOwner, OrAll, ProjectId, ToolScope, Views } from "../../net/protocol.ts";
import { Button, Card, Chip, Empty, FIELD, Section, Sheet } from "../../ui/kit.tsx";
import { useGoes, useHost, usePage, useShown, useUi, useViews } from "../app/context.ts";
import { projects, rowsOf } from "../store/select.ts";
import { useCan, useMayEver } from "../use.ts";
import { named, words } from "../words.ts";
import { FromAgent, Waiting } from "./Answer.tsx";
import { Instructions, Skills } from "./Library.tsx";
import { ago, MarkBadge, May, nameOf, Press, Read } from "./look.tsx";
import { useUnsent } from "./unsent.ts";

export function Atlas() {
  const page = usePage();
  const atlas = useViews((views) => views.atlas);
  const waits = useViews((views) => views.attention?.proposals ?? 0);
  const hasSkills = useViews((views) => (views.library?.skills.length ?? 0) > 0);
  const [part, setPart] = useState("Proposals");
  const mayFind = useMayEver(page.core, "memory.search");
  const mayNote = useMayEver(page.core, "memory.note");
  const mayRebuild = useMayEver(page.core, "memory.rebuild");
  const mayMemory = mayFind || mayNote || mayRebuild;
  const mayInstructions = useMayEver(page.core, "library.instructions");
  const maySkills = useMayEver(page.core, "skill.write") || hasSkills;
  const mayList = useMayEver(page.core, "ledger.list");
  const goes = useGoes(atlas?.session);
  const asked = useViews((views) => rowsOf(views.confirmations).filter((it) => atlas?.tab && it.tab === atlas.tab));
  const name = atlas?.name || "Atlas";
  const shown =
    (part === "Memory" && mayMemory) ||
    (part === "Instructions" && mayInstructions) ||
    (part === "Skills" && maySkills) ||
    (part === "Log" && mayList)
      ? part
      : "Proposals";
  const chip = (it: string, count = 0) => <Chip key={it} on={it === shown} onClick={() => setPart(it)}>{count ? `${it} ${count}` : it}</Chip>;
  return (
    <div class="flex flex-col gap-5 p-2">
      <Card class="mx-1">
        <div class="flex items-center gap-2">
          <div class="min-w-0 flex-1">
            <h1 class="truncate text-lg font-semibold">{name}</h1>
            {atlas?.model ? <p class="truncate text-sm text-muted">{atlas.model}</p> : null}
          </div>
          {atlas ? <MarkBadge mark={atlas.mark} /> : null}
          {goes ? <Button intent="primary" icon="terminal" onClick={goes}>Open chat</Button> : atlas?.session ? null : <Press command="atlas.start" intent="primary" icon="terminal" does={() => page.startsAtlas()}>Start</Press>}
        </div>
        {asked.map((row) => <Waiting key={row.ask} row={row} />)}
        {atlas?.tab ? <FromAgent tab={atlas.tab} title={name} waits={asked.length > 0 || atlas.mark === "waiting"} /> : null}
      </Card>
      <div class="flex flex-wrap gap-2 px-1" role="group" aria-label="Atlas">
        {chip("Proposals", waits)}
        {mayMemory ? chip("Memory") : null}
        {mayInstructions ? chip("Instructions") : null}
        {maySkills ? chip("Skills") : null}
        {mayList ? chip("Log") : null}
      </div>
      {shown === "Memory" ? <Memory atlas={atlas} />
        : shown === "Instructions" ? <Instructions atlas={atlas} />
        : shown === "Skills" ? <Skills />
        : shown === "Log" ? <Log atlas={atlas} />
        : <Proposals atlas={atlas} />}
    </div>
  );
}
type Shown = { readonly atlas: AtlasView | undefined };

const scopeOf = (scope: OrAll<ToolScope>) => ({ projects }: Views): string =>
  "all" in scope ? "everywhere" : [...(scope.projects ?? []).map((it) => projects?.[it]?.name ?? "another project"), ...(scope.folders ?? []), ...(scope.harnesses ?? []).map(nameOf), ...(scope.models ?? [])].join(", ");
function Proposals({ atlas }: Shown) {
  const host = useHost(), waits = useViews((views) => views.attention?.proposals ?? 0), rows = atlas?.proposals ?? [], scopes = useViews((views) => rows.map((it) => scopeOf(it.scope)(views)));
  const more = waits - rows.length, problem = atlas?.proposals_problem;
  return (
    <Section title="Proposals">
      {problem ? <Empty>{problem}</Empty> : null}
      {rows.length || more > 0 ? <p class="px-3 text-sm text-muted">Approve or dismiss these in Deckhand on {host}.</p> : problem ? null : <Empty>{atlas ? "Nothing to review." : "Nothing is known of them yet."}</Empty>}
      <div class="flex flex-col gap-2 px-1">
        {rows.map((it, n) => (
          <Card key={it.proposal}>
            <p class="break-words text-md font-semibold">{it.summary}</p>
            {it.why ? <p class="break-words text-sm text-secondary">{it.why}</p> : null}
            {it.preview ? <pre class="max-h-60 overflow-auto whitespace-pre-wrap break-words rounded-md bg-subtle p-2 font-mono text-code">{it.preview}</pre> : null}
            {it.conflict ? <p class="break-words text-sm text-warning">{it.conflict}</p> : null}
            <p class="break-words text-sm text-muted">{[it.target && named(it.target), scopes[n], ago(it.at)].filter(Boolean).join(" · ")}</p>
          </Card>
        ))}
      </div>
      {more > 0 ? <Empty>{more} more there, like skills and plugins to look through.</Empty> : null}
    </Section>
  );
}

const MOST = 30;
function Memory({ atlas }: Shown) {
  const page = usePage();
  const host = useHost();
  const isPhone = useUi((it) => it.isPhone);
  const isOff = useViews((views) => views.settings?.memory_on === false);
  const epoch = useShown((it) => it.welcome?.store_epoch);
  const [typed, setTyped] = useState("");
  const [asked, asks] = useState({ words: "", nth: 0 });
  const [adding, setAdding] = useState(false);
  const [opened, setOpened] = useState<MemoryRef | null>(null);

  useEffect(() => {
    setAdding(false);
    setOpened(null);
  }, [epoch]);

  const rebuild = async () => {
    const ended = await page.run("memory.rebuild", {});
    if (ended.end === "ok") page.says("Rebuilding memory index…");
  };

  return (
    <Section
      title="Memory"
      end={
        <div class="flex flex-wrap gap-1">
          {!isOff ? (
            <May command="memory.note">
              <Button icon="plus" onClick={() => setAdding((v) => !v)}>
                {adding ? "Cancel note" : "New note"}
              </Button>
            </May>
          ) : null}
          <Press command="memory.rebuild" disabled={!!atlas?.memory_indexing} does={rebuild}>
            Rebuild index
          </Press>
        </div>
      }
    >
      {isOff ? <Empty>Memory is off. Turn it on in Deckhand on {host}.</Empty> : null}
      {atlas?.notes_problem ? <Empty>{atlas.notes_problem}</Empty> : null}
      {atlas?.memory_indexing ? <Empty>Memory is still being indexed, so not everything can be found yet.</Empty> : null}
      {adding && !isOff ? (
        <NewNoteForm
          onSaved={() => {
            setAdding(false);
            asks((cur) => ({ words: cur.words, nth: cur.nth + 1 }));
          }}
        />
      ) : null}
      {/* Memory search is independent of sidebar/session filters. */}
      <May command="memory.search">
        <form class="flex gap-2 px-1 pb-2" role="search" onSubmit={(event) => (event.preventDefault(), asks({ words: typed.trim(), nth: asked.nth + 1 }))}>
          <input class={FIELD} type="search" enterkeyhint="search" aria-label="Search memory and past conversations" placeholder="Search memory and past conversations" value={typed} onInput={(event) => setTyped(event.currentTarget.value)} />
          <Button type="submit" icon="search" label="Search memory" />
        </form>
        <Hits
          words={asked.words}
          since={[asked.nth, atlas?.last_change, atlas?.memory_indexing]}
          isWhole={!!atlas && !atlas.notes_problem && !atlas.memory_indexing}
          onOpen={setOpened}
        />
      </May>
      {opened ? (
        <Sheet title="Memory item" isPhone={isPhone} onClose={() => setOpened(null)}>
          <MemoryReader
            what={opened}
            isOff={isOff}
            onUpdated={() => asks((cur) => ({ words: cur.words, nth: cur.nth + 1 }))}
          />
        </Sheet>
      ) : null}
    </Section>
  );
}

function NewNoteForm({ onSaved }: { onSaved: () => void }) {
  const page = usePage();
  const mayNote = useMayEver(page.core, "memory.note");
  const allProjects = useViews(projects);
  const [text, setText] = useState("");
  const [ownerProject, setOwnerProject] = useState<ProjectId | "everyone">("everyone");
  const [busy, setBusy] = useState(false);

  const trimmed = text.trim();
  useUnsent(page.core, trimmed.length > 0, () => {
    setText("");
    setOwnerProject("everyone");
  });

  const submit = async (event: Event) => {
    event.preventDefault();
    if (!mayNote || !trimmed || busy) return;
    setBusy(true);
    try {
      const owner: NoteOwner = ownerProject === "everyone" ? { kind: "everyone" } : { kind: "project", project: ownerProject };
      const ended = await page.run("memory.note", { text: trimmed, owner });
      if (ended.end === "ok") {
        setText("");
        page.says("Saved memory note.");
        onSaved();
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card class="mx-1 mb-2">
      <form class="flex flex-col gap-2" onSubmit={(e) => void submit(e)}>
        <textarea
          class={FIELD}
          rows={3}
          aria-label="Memory note"
          placeholder="Write a note to remember…"
          value={text}
          readOnly={busy}
          onInput={(e) => setText(e.currentTarget.value)}
        />
        <div class="flex flex-wrap gap-2" role="group" aria-label="Note owner">
          <Chip on={ownerProject === "everyone"} onClick={() => setOwnerProject("everyone")}>Everyone</Chip>
          {allProjects.filter((p) => !p.missing).map((p) => (
            <Chip key={p.project} on={ownerProject === p.project} onClick={() => setOwnerProject(p.project)}>{p.name}</Chip>
          ))}
        </div>
        <May command="memory.note">
          <div class="flex flex-wrap gap-2">
            <Button type="submit" intent="primary" isBusy={busy} disabled={!trimmed}>
              Save note
            </Button>
          </div>
        </May>
      </form>
    </Card>
  );
}

/** Without words: the notes that are newest. Supports "Load more" pagination without losing stale-reply guards. */
function Hits({ words: query, since, isWhole, onOpen }: { words: string; since: unknown; isWhole: boolean; onOpen: (what: MemoryRef) => void }) {
  const { core } = usePage();
  const names = useViews((views) => views.projects);
  const may = useCan(core, "memory.search");
  const mayOpen = useMayEver(core, "memory.open");
  const no = useShown((it) => it.link.no);
  const baseArgs: MemorySearch = query ? { words: query, limit: MOST } : { only: "notes", limit: MOST };
  const asking = useRef("");
  if (may) asking.current = JSON.stringify([baseArgs, since, no]);
  const { current } = asking;

  const [state, setState] = useState<{
    readonly asking: string;
    readonly hits: readonly MemoryHit[];
    readonly after?: string;
    readonly indexed?: number;
    readonly error?: string;
  } | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);

  useEffect(() => {
    let isOver = !may;
    setLoadingMore(false);
    if (may) {
      void core.run("memory.search", baseArgs).then((ended) => {
        if (isOver) return;
        if (ended.end === "ok") {
          setState({ asking: current, hits: ended.reply.hits, after: ended.reply.after, indexed: ended.reply.indexed });
        } else {
          setState({ asking: current, hits: [], error: words(ended) ?? "The answer to that was lost." });
        }
      });
    }
    return () => {
      isOver = true;
    };
  }, [core, may, current]);

  if (state?.asking !== current) return <Empty>Reading…</Empty>;
  if (state.error) return <Empty>{state.error}</Empty>;

  const loadMore = async () => {
    if (!state.after || loadingMore) return;
    const reqKey = current;
    setLoadingMore(true);
    try {
      const ended = await core.run("memory.search", { ...baseArgs, after: state.after });
      if (asking.current !== reqKey) return;
      if (ended.end === "ok") {
        setState((prev) => {
          if (!prev || prev.asking !== reqKey) return prev;
          const seen = new Set(prev.hits.map((h) => h.open));
          const nextHits = [...prev.hits, ...ended.reply.hits.filter((h) => !seen.has(h.open))];
          return { asking: reqKey, hits: nextHits, after: ended.reply.after, indexed: ended.reply.indexed };
        });
      }
    } finally {
      if (asking.current === reqKey) setLoadingMore(false);
    }
  };

  const { hits, after, indexed } = state;

  return (
    <>
      {indexed !== undefined && indexed < 1000 ? <Empty>Only {Math.floor(indexed / 10)}% could be searched so far.</Empty> : null}
      {hits.map((it) => (
        <article key={it.open} class="flex flex-col gap-1 border-b border-subtle px-3 py-2">
          <div class="flex items-start gap-2">
            <h3 class="min-w-0 flex-1 break-words text-md font-semibold">{it.title}</h3>
            {mayOpen ? <Button intent="ghost" label={`Open ${it.title}`} onClick={() => onOpen(it.open)}>Open</Button> : null}
          </div>
          {it.snippet ? <p class="line-clamp-6 whitespace-pre-wrap break-words text-md text-secondary">{it.snippet}</p> : null}
          <p class="text-sm text-muted">{[it.owner_name ?? names?.[it.project!]?.name, it.harness && nameOf(it.harness), ago(it.date)].filter(Boolean).join(" · ")}</p>
        </article>
      ))}
      {hits.length ? null : <Empty>{(query ? `Nothing matches “${query}”` : "Nothing remembered") + (isWhole && (indexed ?? 1000) >= 1000 ? (query ? "." : " yet.") : " in what could be read.")}</Empty>}
      {after ? (
        <div class="flex flex-wrap items-center gap-2 px-3 py-1">
          <p class="min-w-0 flex-1 text-md text-muted">There are more than these {hits.length}: search for them or load more.</p>
          <May command="memory.search">
            <Button isBusy={loadingMore} onClick={() => void loadMore()}>Load more</Button>
          </May>
        </div>
      ) : null}
    </>
  );
}

function MemoryReader({ what, isOff, onUpdated }: { what: MemoryRef; isOff: boolean; onUpdated: () => void }) {
  const page = usePage();
  const [rev, setRev] = useState(0);
  const [morePages, setMorePages] = useState<readonly MemoryOpenReply[]>([]);
  const [loadingMore, setLoadingMore] = useState(false);

  useEffect(() => {
    setMorePages([]);
    setLoadingMore(false);
  }, [what, rev]);

  return (
    <May command="memory.open">
      <Read command="memory.open" args={{ what }} since={rev}>
        {(first) => {
          const allPages = [first, ...morePages];
          const lastPage = allPages[allPages.length - 1];
          const allText = allPages.map((p) => p.text).filter(Boolean).join("\n\n");
          const allTurns = allPages.flatMap((p) => p.turns ?? []);

          const loadMore = async () => {
            if (!lastPage.after || loadingMore) return;
            setLoadingMore(true);
            try {
              const ended = await page.run("memory.open", { what, after: lastPage.after });
              if (ended.end === "ok") setMorePages((prev) => [...prev, ended.reply]);
            } finally {
              setLoadingMore(false);
            }
          };

          return (
            <div class="flex flex-col gap-3">
              <div class="flex flex-col gap-1">
                <h2 class="break-words text-md font-semibold">{first.title}</h2>
                <p class="text-sm text-muted">{ago(first.date)}</p>
              </div>
              {allText ? <pre class="max-h-72 overflow-auto whitespace-pre-wrap break-words rounded-md bg-subtle p-3 font-mono text-code">{allText}</pre> : null}
              {allTurns.length ? (
                <div class="flex flex-col gap-1">
                  {allTurns.map((t) => (
                    <p key={t.turn} class="break-words text-sm text-secondary">
                      <strong>{t.speaker} #{t.turn}:</strong> {t.first_line}
                    </p>
                  ))}
                </div>
              ) : null}
              {lastPage.after ? (
                <div class="flex">
                  <Button isBusy={loadingMore} onClick={() => void loadMore()}>Load more</Button>
                </div>
              ) : null}
              {first.note ? (
                first.note.locked ? (
                  <Empty>This note is locked and cannot be edited here.</Empty>
                ) : isOff ? (
                  <Empty>Memory is off: editing notes requires turning memory on at the Mac.</Empty>
                ) : (
                  <EditNoteForm
                    key={first.note.note}
                    note={first.note}
                    onSaved={() => {
                      setRev((n) => n + 1);
                      onUpdated();
                    }}
                  />
                )
              ) : null}
            </div>
          );
        }}
      </Read>
    </May>
  );
}

function EditNoteForm({ note, onSaved }: { note: NonNullable<MemoryOpenReply["note"]>; onSaved: () => void }) {
  const page = usePage();
  const [editing, setEditing] = useState(false);
  const [text, setText] = useState(note.text);
  const [busy, setBusy] = useState(false);

  const trimmed = text.trim();
  const isDirty = editing && trimmed !== note.text.trim();
  useUnsent(page.core, isDirty, () => {
    setEditing(false);
    setText(note.text);
  });

  const submit = async (event: Event) => {
    event.preventDefault();
    if (!trimmed || busy) return;
    setBusy(true);
    try {
      const ended = await page.run("memory.note", { text: trimmed, replace: note.note, owner: note.owner });
      if (ended.end === "ok") {
        setEditing(false);
        page.says("Updated memory note.");
        onSaved();
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <May command="memory.note">
      {!editing ? (
        <div class="flex">
          <Button onClick={() => setEditing(true)}>Edit note</Button>
        </div>
      ) : (
        <form class="flex flex-col gap-2" onSubmit={(e) => void submit(e)}>
          <textarea
            class={FIELD}
            rows={4}
            aria-label="Edit memory note"
            value={text}
            readOnly={busy}
            onInput={(e) => setText(e.currentTarget.value)}
          />
          <div class="flex flex-wrap gap-2">
            <Button onClick={() => (setEditing(false), setText(note.text))}>Cancel edit</Button>
            <Button type="submit" intent="primary" isBusy={busy} disabled={!trimmed}>
              Save edited note
            </Button>
          </div>
        </form>
      )}
    </May>
  );
}

const WHO: { readonly [K in Caller["kind"]]: string } = {
  user_here: "You", user_in_browser: "You, in a browser", user_elsewhere: "You, on another machine", agent: "An agent", sandboxed: "An agent in a sandbox", script: "A script", plugin: "A plugin", app: "An app", tab_host: "An app", core: "Deckhand",
};
const whoDid = (by: Caller | undefined): string => (!by ? "Past Deckhand" : by.kind === "agent" && by.role !== "tab_agent" ? { atlas: "Atlas", job: "A job" }[by.role] : WHO[by.kind]);
const STANDS: { readonly [S in LedgerState]: string } = { active: "", pending: "Not done yet", reverted: "Undone", changed_outside: "Changed since" };
function Log({ atlas }: Shown) {
  return (
    <Section title="Changes made">
      <Read command="ledger.list" args={{ limit: MOST }} since={atlas?.last_change}>
        {({ changes, after, unreadable, recovered }) => <>
          {[unreadable, recovered].map((it) => (it ? <Empty key={it}>{it}</Empty> : null))}
          {changes.length || unreadable ? null : <Empty>No changes yet.</Empty>}
          {changes.map((it) => <Change key={it.change} row={it} />)}
          {after ? <Empty>There are older ones than these {changes.length}.</Empty> : null}
        </>}
      </Read>
    </Section>
  );
}
function Change({ row }: { row: LedgerRow }) {
  const page = usePage(), others = row.undone_with?.length ?? 0;
  const undoes = async () => {
    const ended = await page.run("ledger.undo", { what: { kind: "change", change: row.change } });
    if (ended.end !== "ok") return;
    const { conflict, skipped } = ended.reply;
    if (conflict) page.says(`Nothing was undone: ${conflict.why}`, true);
    else if (skipped.length) page.says(`Not undone: ${skipped.join(", ")}`, true);
  };
  return (
    <div class="flex items-center gap-2 border-b border-subtle px-3 py-2">
      <div class="min-w-0 flex-1">
        <p class="break-words text-md">{row.summary ?? `${row.action} ${named(row.path)}`}</p>
        <p class="text-sm text-muted">{[whoDid(row.by), ago(row.at), STANDS[row.state], row.undoable && others ? `Undo takes ${others} more back with it` : ""].filter(Boolean).join(" · ")}</p>
      </div>
      {row.undoable ? <Press key={row.undone_with?.join()} command="ledger.undo" does={undoes}>Undo</Press> : null}
    </div>
  );
}
