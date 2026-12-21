// Atlas: its conversation, what it proposes (approved at the Mac only: proposal_approve is the
// local user's), what it remembers, and what it changed, with Undo.

import { useState } from "preact/hooks";
import { useClient } from "../app/ctx.ts";
import { useApp } from "../store/hooks.ts";
import { sessionRow } from "../store/select.ts";
import type { MemoryItem } from "../store/types.ts";
import { ago, Badge, Button, Card, Chip, Empty, FIELD, Section, stateOf } from "../ui/kit.tsx";
import { Answers } from "./Answer.tsx";

type Part = "inbox" | "memory" | "log";

export function Atlas() {
  const client = useClient();
  const name = useApp((s) => s.atlas.name || "Atlas");
  const session = useApp((s) => s.atlas.session ?? 0);
  const row = useApp(sessionRow(session));
  const model = useApp((s) => s.atlas.status?.model);
  const pendingCount = useApp((s) => s.atlas.inbox?.count ?? 0);
  const [part, setPart] = useState<Part>("inbox");
  const state = row && stateOf(row);
  return (
    <div class="flex flex-col gap-5 p-2">
      <Card class="mx-1">
        <div class="flex items-center gap-2">
          <div class="min-w-0 flex-1">
            <h1 class="truncate text-lg font-semibold">{name}</h1>
            {model ? <p class="truncate text-sm text-muted">{model}</p> : null}
          </div>
          {state ? <Badge tone={state.tone}>{state.word}</Badge> : null}
          <Button intent="primary" icon="terminal" busy="set_home" onClick={() => void client.open({ type: "set_home", open: true })}>
            {row ? "Open chat" : "Start"}
          </Button>
        </div>
        {row ? <Answers session={session} /> : null}
      </Card>
      <div class="flex gap-2 px-1" role="group" aria-label="Atlas">
        <Chip on={part === "inbox"} onClick={() => setPart("inbox")}>Proposals{pendingCount ? ` ${pendingCount}` : ""}</Chip>
        <Chip on={part === "memory"} onClick={() => setPart("memory")}>Memory</Chip>
        <Chip on={part === "log"} onClick={() => setPart("log")}>Log</Chip>
      </div>
      {part === "inbox" ? <Inbox /> : part === "memory" ? <Memory /> : <Log />}
    </div>
  );
}

function Inbox() {
  const inbox = useApp((s) => s.atlas.inbox);
  const host = useApp((s) => s.connection.host || "your Mac");
  const items = inbox?.items ?? [];
  return (
    <Section title="Proposals">
      {inbox?.error ? <Empty>{inbox.error}</Empty> : null}
      {items.length ? <p class="px-3 text-sm text-muted">Approve or dismiss these in Deckhand on {host}.</p> : <Empty>Nothing to review.</Empty>}
      <div class="flex flex-col gap-2 px-1">
        {items.map((p) => (
          <Card key={p.id}>
            <p class="text-md font-semibold">{p.summary}</p>
            {p.why ? <p class="text-sm text-secondary">{p.why}</p> : null}
            {p.preview ? <pre class="max-h-60 overflow-auto whitespace-pre-wrap rounded-md bg-subtle p-2 font-mono text-code">{p.preview}</pre> : null}
            <p class="text-sm text-muted">{[p.target, p.scope, ago(p.created_ts)].filter(Boolean).join(" · ")}</p>
          </Card>
        ))}
      </div>
    </Section>
  );
}

interface Hit {
  id: string;
  kind?: string;
  title?: string;
  excerpt?: string;
  project?: string;
  date?: string;
}
function Memory() {
  const client = useClient();
  const memory = useApp((s) => s.atlas.memory);
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<{ query: string; hits: Hit[]; error: string } | null>(null);
  const search = async () => {
    const q = query.trim();
    if (!q) return setFound(null);
    const r = await client.run({ type: "memory_search", query: q, limit: 30, all_projects: true }, { quiet: true });
    setFound({ query: q, hits: r.data?.hits ?? [], error: r.ok ? "" : r.error || "The search did not run" });
  };
  const recent: MemoryItem[] = memory?.recent ?? [];
  return (
    <Section title="Memory" count={memory?.total}>
      <form
        class="flex gap-2 px-1 pb-2"
        role="search"
        onSubmit={(e) => {
          e.preventDefault();
          void search();
        }}
      >
        <input class={FIELD} type="search" enterkeyhint="search" aria-label="Search memory and past conversations" placeholder="Search memory and past conversations" value={query} onInput={(e) => setQuery(e.currentTarget.value)} />
        <Button type="submit" icon="search" label="Search" busy="memory_search" />
      </form>
      {memory?.indexing ? <Empty>Indexing…</Empty> : null}
      {found ? (
        found.error ? <Empty>{found.error}</Empty> : found.hits.length ? found.hits.map((h) => <Note key={h.id} title={h.title || h.kind || ""} body={h.excerpt} sub={[h.project, h.date]} />) : <Empty>Nothing matches “{found.query}”.</Empty>
      ) : recent.length ? (
        recent.map((m) => <Note key={m.id} title={m.title} body={m.body} sub={[m.project, m.date]} />)
      ) : (
        <Empty>{memory?.error || "Nothing remembered yet."}</Empty>
      )}
    </Section>
  );
}

function Note({ title, body, sub }: { title: string; body?: string; sub: (string | undefined)[] }) {
  return (
    <article class="flex flex-col gap-1 border-b border-subtle px-3 py-2">
      <h3 class="text-md font-semibold">{title}</h3>
      {body ? <p class="line-clamp-6 whitespace-pre-wrap text-md text-secondary">{body}</p> : null}
      <p class="text-sm text-muted">{sub.filter(Boolean).join(" · ")}</p>
    </article>
  );
}

function Log() {
  const client = useClient();
  const log = useApp((s) => s.atlas.log);
  const items = log?.items ?? [];
  return (
    <Section title="Changes made">
      {log?.error ? <Empty>{log.error}</Empty> : items.length ? null : <Empty>No changes yet.</Empty>}
      {items.map((c) => (
        <div key={c.change_id} class="flex items-center gap-2 border-b border-subtle px-3 py-2">
          <div class="min-w-0 flex-1">
            <p class="text-md">{c.summary}</p>
            <p class="text-sm text-muted">{[c.actor, ago(c.ts)].filter(Boolean).join(" · ")}</p>
          </div>
          {c.undoable && client.can("ledger_undo") ? <Button busy={`undo:${c.change_id}`} onClick={() => void client.run({ type: "ledger_undo", change_id: c.change_id }, { key: `undo:${c.change_id}` })}>Undo</Button> : null}
        </div>
      ))}
    </Section>
  );
}
