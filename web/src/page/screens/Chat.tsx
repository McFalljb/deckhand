// A terminal-less agent's conversation. The core replaces whole items, including an unfinished reply or tool call.

import { useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import type { AgentId, ChatItem, ChatSaid, Serial, TabRow } from "../../net/protocol.ts";
import { compareSerials } from "../../net/replica.ts";
import { Empty } from "../../ui/kit.tsx";
import { useViews } from "../app/context.ts";
import { Reply } from "./Answer.tsx";
import { Todos } from "./Agent.tsx";

export function Chat({ row, agent }: { row: TabRow; agent: AgentId }) {
  const items = useViews(({ chat }) => chat?.[agent]);
  return items && <div key={agent} class="flex min-h-0 flex-1 flex-col gap-2 p-2">
    <Conversation items={items} />
    <Reply agent={agent} tab={row.tab} title={row.title} />
  </div>;
}

// Only the rows in and just outside the viewport are mounted. Until we see a row, leave room for a short message.
const ESTIMATE = 84;
function Conversation({ items }: { items: Readonly<Partial<Record<Serial, ChatItem>>> }) {
  const ids = useMemo(() => Object.keys(items).sort(compareSerials), [items]);
  const box = useRef<HTMLDivElement>(null), measured = useRef(new WeakMap<ChatItem, number>());
  // A null top follows the last line. Only scrolling (not a longer answer) changes that choice.
  const [view, set] = useState<{ top: number | null; height: number }>({ top: null, height: 600 });
  const offsets = [0];
  for (const id of ids) offsets.push(offsets.at(-1)! + (measured.current.get(items[id]!) ?? ESTIMATE));
  const total = offsets.at(-1)!, top = view.top ?? total - view.height;
  let first = 0, end = ids.length;
  while (first < end && offsets[first + 1] < top - ESTIMATE) first++;
  while (end > first && offsets[end - 1] > top + view.height + ESTIMATE) end--;
  useLayoutEffect(() => {
    const el = box.current!;
    const measure = () => {
      let changed = el.clientHeight !== view.height;
      for (const [i, node] of Array.from(el.children[0].children).entries()) {
        const height = node.getBoundingClientRect().height, item = items[ids[first + i]];
        if (height && item && measured.current.get(item) !== height) {
          measured.current.set(item, height);
          changed = true;
        }
      }
      if (changed) set((old) => ({ ...old, height: el.clientHeight }));
      if (view.top === null) el.scrollTop = el.scrollHeight;
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [items, view]);
  return <div role="log" aria-label="Chat" ref={box} class="min-h-0 flex-1 overflow-y-auto overscroll-contain" onScroll={({ currentTarget: el }) => {
    const top = el.scrollHeight - el.scrollTop - el.clientHeight <= 2 ? null : el.scrollTop;
    if (view.top !== top) set({ top, height: el.clientHeight });
  }}>
    <div style={{ paddingTop: offsets[first], paddingBottom: total - offsets[end] }}>
      {ids.length ? ids.slice(first, end).map((id) => <Message key={id} said={items[id]!.said} />) : <Empty>No messages yet.</Empty>}
    </div>
  </div>;
}

function Message({ said }: { said: ChatSaid }) {
  const title = said.kind === "tool" ? `${said.title || said.name} · ${said.running ? "Running" : said.failed ? "Failed" : "Done"}` : { user: "You", agent: "Agent", thinking: "Thinking", plan: "Plan", note: "Deckhand" }[said.kind];
  return <article class="whitespace-pre-wrap break-words border-b border-subtle px-2 py-3 text-md">
    <h3 class="mb-1 text-sm font-semibold text-secondary">{title}{"unfinished" in said && said.unfinished ? "…" : ""}</h3>
    {said.kind === "plan" ? <Todos rows={said.todos} /> : said.kind === "tool" ? <code>{[said.input, said.output].filter(Boolean).join("\n")}</code> : said.text}
  </article>;
}
