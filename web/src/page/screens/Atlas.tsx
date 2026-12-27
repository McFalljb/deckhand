// Atlas: its conversation, what it proposes, what is remembered, and what agents changed, with Undo. Proposals are only to be read
// here: the user agrees to them at the machine itself.

import { useState } from "preact/hooks";
import type { AtlasView, Caller, LedgerRow, LedgerState, MemorySearch, OrAll, ToolScope, Views } from "../../net/protocol.ts";
import { Button, Card, Chip, Empty, FIELD, Section } from "../../ui/kit.tsx";
import { useGoes, useHost, usePage, useViews } from "../app/context.ts";
import { rowsOf } from "../store/select.ts";
import { useMayEver } from "../use.ts";
import { named } from "../words.ts";
import { FromAgent, Waiting } from "./Answer.tsx";
import { ago, MarkBadge, May, nameOf, Press, Read } from "./look.tsx";

export function Atlas() {
  const page = usePage(), atlas = useViews((views) => views.atlas), waits = useViews((views) => views.attention?.proposals ?? 0), [part, setPart] = useState("Proposals"), mayFind = useMayEver(page.core, "memory.search"), mayList = useMayEver(page.core, "ledger.list");
  const goes = useGoes(atlas?.session), asked = useViews((views) => rowsOf(views.confirmations).filter((it) => atlas?.tab && it.tab === atlas.tab)), name = atlas?.name || "Atlas";
  const shown = (part === "Memory" && mayFind) || (part === "Log" && mayList) ? part : "Proposals";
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
        {chip("Proposals", waits)}{mayFind ? chip("Memory") : null}{mayList ? chip("Log") : null}
      </div>
      {shown === "Memory" ? <Memory atlas={atlas} /> : shown === "Log" ? <Log atlas={atlas} /> : <Proposals atlas={atlas} />}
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
  const host = useHost(), isOff = useViews((views) => views.settings?.memory_on === false), [typed, setTyped] = useState(""), [asked, asks] = useState({ words: "", nth: 0 });
  return (
    <Section title="Memory">
      {isOff ? <Empty>Memory is off. Turn it on in Deckhand on {host}.</Empty> : null}
      {atlas?.notes_problem ? <Empty>{atlas.notes_problem}</Empty> : null}
      {atlas?.memory_indexing ? <Empty>Memory is still being indexed, so not everything can be found yet.</Empty> : null}
      <May command="memory.search">
        <form class="flex gap-2 px-1 pb-2" role="search" onSubmit={(event) => (event.preventDefault(), asks({ words: typed.trim(), nth: asked.nth + 1 }))}>
          <input class={FIELD} type="search" enterkeyhint="search" aria-label="Search memory and past conversations" placeholder="Search memory and past conversations" value={typed} onInput={(event) => setTyped(event.currentTarget.value)} />
          <Button type="submit" icon="search" label="Search memory" />
        </form>
        <Hits words={asked.words} since={[asked.nth, atlas?.last_change, atlas?.memory_indexing]} isWhole={!!atlas && !atlas.notes_problem && !atlas.memory_indexing} />
      </May>
    </Section>
  );
}
/** Without words: the notes that are newest. `isWhole`: if nothing is found, there is nothing. */
function Hits({ words, since, isWhole }: { words: string; since: unknown; isWhole: boolean }) {
  const names = useViews((views) => views.projects), args: MemorySearch = words ? { words, limit: MOST } : { only: "notes", limit: MOST };
  return (
    <Read command="memory.search" args={args} since={since}>
      {({ hits, after, indexed }) => <>
        {indexed !== undefined && indexed < 1000 ? <Empty>Only {Math.floor(indexed / 10)}% could be searched so far.</Empty> : null}
        {hits.map((it) => (
          <article key={it.open} class="flex flex-col gap-1 border-b border-subtle px-3 py-2">
            <h3 class="break-words text-md font-semibold">{it.title}</h3>
            {it.snippet ? <p class="line-clamp-6 whitespace-pre-wrap break-words text-md text-secondary">{it.snippet}</p> : null}
            <p class="text-sm text-muted">{[it.owner_name ?? names?.[it.project!]?.name, it.harness && nameOf(it.harness), ago(it.date)].filter(Boolean).join(" · ")}</p>
          </article>
        ))}
        {hits.length ? null : <Empty>{(words ? `Nothing matches “${words}”` : "Nothing remembered") + (isWhole && (indexed ?? 1000) >= 1000 ? (words ? "." : " yet.") : " in what could be read.")}</Empty>}
        {after ? <Empty>There are more than these {hits.length}: search for them.</Empty> : null}
      </>}
    </Read>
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
