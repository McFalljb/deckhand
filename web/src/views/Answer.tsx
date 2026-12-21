// What an agent asks, answered where it is read: an action item's choices and text (pi's own
// questions), or a message to an agent that finished its turn. A prompt only its terminal can take
// (a permission, a login) opens the terminal.

import { useState } from "preact/hooks";
import { useClient } from "../app/ctx.ts";
import { useApp } from "../store/hooks.ts";
import { leadAgent } from "../store/select.ts";
import type { ActionItem, AgentRow } from "../store/types.ts";
import { Badge, Button, cx, FIELD, TAP } from "../ui/kit.tsx";

// A question asked again under its id (its rev moves) starts blank: what was picked and typed was
// for the other one.
export const ActionItemForm = (p: { item: ActionItem; tab: number }) => <ItemForm key={`${p.tab}:${p.item.id}:${p.item.rev}`} {...p} />;

function ItemForm({ item, tab }: { item: ActionItem; tab: number }) {
  const client = useClient();
  const [picked, setPicked] = useState<number[]>([]);
  const [text, setText] = useState("");
  const key = `answer:${tab}:${item.id}`;
  const options = item.options ?? [];
  const sent = item.status === "answered_pending";
  const send = async (selected: number[]) => {
    const r = await client.run({ type: "action_item_answer", tab_id: tab, item_id: item.id, rev: item.rev, selected, text: text.trim() }, { key });
    if (r.ok) {
      setText("");
      setPicked([]);
    }
  };
  const tap = (i: number) => {
    if (item.mode === "single") return void send([i]);
    setPicked(picked.includes(i) ? picked.filter((x) => x !== i) : [...picked, i]);
  };
  const writes = item.free_text || item.mode === "open" || !options.length;
  return (
    <form
      class="flex flex-col gap-2"
      aria-label={item.title}
      onSubmit={(e) => {
        e.preventDefault();
        void send(picked);
      }}
    >
      <p class="text-md font-semibold text-primary">{item.title}</p>
      {item.context ? <p class="whitespace-pre-wrap text-sm text-secondary">{item.context}</p> : null}
      {sent ? <Badge tone="info">Answered: goes when its turn ends</Badge> : null}
      {options.map((o, i) => (
        <button
          key={i}
          type="button"
          aria-pressed={item.mode === "multi" ? picked.includes(i) : undefined}
          onClick={() => tap(i)}
          class={cx(TAP, "flex cursor-pointer touch-manipulation flex-col items-start justify-center rounded-md border px-3 py-2 text-left hover:bg-hover active:bg-active", picked.includes(i) ? "border-focus bg-selected" : "border-default bg-elevated")}
        >
          <span class="text-md text-primary">{o.label}</span>
          {o.description ? <span class="text-sm text-muted">{o.description}</span> : null}
        </button>
      ))}
      {writes ? <input class={FIELD} aria-label={`Your answer to ${item.title}`} placeholder="Your answer" value={text} onInput={(e) => setText(e.currentTarget.value)} /> : null}
      {writes || item.mode === "multi" ? (
        <Button type="submit" intent="primary" busy={key} disabled={!picked.length && !text.trim()}>
          Send answer
        </Button>
      ) : null}
    </form>
  );
}

// A message to the agent as the user (never into a prompt it waits at: that is its terminal's).
export function Reply({ agent }: { agent: AgentRow }) {
  const client = useClient();
  const [text, setText] = useState("");
  const key = `reply:${agent.tab}`;
  const type = agent.harness === "pi" ? "pi_prompt" : "claude_prompt";
  if (!client.can(type)) return null;
  return (
    <form
      class="flex gap-2"
      onSubmit={async (e) => {
        e.preventDefault();
        if (!text.trim()) return;
        const r = await client.run({ type, tab_id: agent.tab, text }, { key });
        if (r.ok) setText("");
      }}
    >
      <input class={FIELD} aria-label="Reply" placeholder="Reply…" value={text} onInput={(e) => setText(e.currentTarget.value)} />
      <Button type="submit" intent="primary" icon="send" label="Send reply" busy={key} disabled={!text.trim()} />
    </form>
  );
}

// Everything one session needs of the user.
export function Answers({ session }: { session: number }) {
  const client = useClient();
  const agent = useApp(leadAgent(session));
  if (!agent) return null;
  const items = agent.action_items ?? [];
  return (
    <>
      {agent.last_message ? <p class="line-clamp-4 whitespace-pre-wrap text-sm text-secondary">{agent.last_message}</p> : null}
      {client.can("action_item_answer") ? items.map((x) => <ActionItemForm key={x.id} item={x} tab={agent.tab} />) : null}
      {agent.waiting ? (
        <Button intent="primary" icon="terminal" onClick={() => (agent.tab ? client.focusTab(agent.tab, session) : client.focusSession(session))}>
          Answer in its terminal
        </Button>
      ) : items.length ? null : (
        // another agent leads now: what was typed was for the first
        <Reply key={agent.tab} agent={agent} />
      )}
    </>
  );
}
