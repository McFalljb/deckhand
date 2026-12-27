// What somebody asks the user, answered where it is read. Three things ask: an agent that waits for its answer (`ask.answer`), an
// agent that goes on meanwhile (an action item), and an agent that ended its turn, which can be told what to do next.

import type { AgentId, AskOption, AskRow, TabId } from "../../net/protocol.ts";
import { asks, isInBar } from "../../net/asks.ts";
import type { Ended } from "../../net/requests.ts";
import { Badge, Button, cx, FIELD, TAP } from "../../ui/kit.tsx";
import { useGoes, useHost, usePage, useShown, useViews } from "../app/context.ts";
import { answerNow, change, isEmpty, keyOf, type Draft, type For } from "../store/drafts.ts";
import { keyOf as actionKey, type Page } from "../store/page.ts";
import { agentTab, type AgentTab } from "../store/select.ts";
import { useMayEver, useStore } from "../use.ts";

/** What is typed here, and how it is sent: it stays until the core has taken it. */
function useDraft(of: For, title: string, send: (page: Page, draft: Draft) => Promise<Ended>) {
  const page = usePage(), key = keyOf(of), kept = useStore(page.drafts, (it) => it.get(key));
  const changes = () => answerNow(page.core.shown.getState().views, of);
  const draft = kept ?? { of, title, chosen: [], text: "", changes: changes(), isSending: false, mayBeSent: false, isOver: false };
  const set = (more: Partial<Draft>) => change(page.drafts, key, { ...draft, mayBeSent: false, ...more });
  const sends = async (more: Partial<Draft> = {}) => {
    const now = { ...draft, ...more, isSending: true };
    if (draft.isSending || isEmpty(now) || page.drafts.getState().get(key) !== kept) return;
    change(page.drafts, key, now);
    const ended = await send(page, now), { end } = ended;
    // (they are told that somebody has answered since, and the page has that answer by now. If they send it all the same, it takes the place of it)
    const isLate = ended.end === "refused" && ["stale", "already_answered"].includes(ended.refusal.code);
    // The user may already be writing the next message, or the pairing or store may have ended.
    if (page.drafts.getState().get(key) === now) change(page.drafts, key, end === "ok" || end === "done" ? null : { ...now, ...(isLate ? { changes: changes() } : {}), isSending: false, mayBeSent: now.mayBeSent || end === "unknown" });
  };
  return { draft, set, sends };
}

interface Asks {
  readonly question: string;
  readonly context?: string;
  readonly options?: readonly AskOption[];
  readonly several?: boolean;
  readonly free_text?: boolean;
}
function Question({ of, asks, note, send }: { of: For; asks: Asks; note?: string; send: (page: Page, draft: Draft) => Promise<Ended> }) {
  const { question, context, options = [], several = false } = asks, writes = asks.free_text || !options.length;
  const { draft, set, sends } = useDraft(of, question, send), { chosen, isSending } = draft;
  const isPicked = (at: number) => chosen.some((it) => it.at === at);
  const picks = (at: number, label: string) => (several ? set({ chosen: isPicked(at) ? chosen.filter((it) => it.at !== at) : [...chosen, { at, label }] }) : void sends({ chosen: [{ at, label }] }));
  return (
    <form class="flex flex-col gap-2" aria-label={question} onSubmit={(event) => (event.preventDefault(), void sends())}>
      <p class="whitespace-pre-wrap break-words text-md font-semibold text-primary">{question}</p>
      {context ? <p class="whitespace-pre-wrap break-words text-sm text-secondary">{context}</p> : null}
      {note ? <Badge tone="info">{note}</Badge> : null}
      {options.map(({ label, about }, at) => <Option key={at} label={label} about={about} isOn={several ? isPicked(at) : undefined} isBusy={isSending} onClick={() => picks(at, label)} />)}
      {writes ? <input class={FIELD} aria-label={`Your answer to ${question}`} placeholder="Your answer" value={draft.text} readOnly={isSending} onInput={(event) => set({ text: event.currentTarget.value })} /> : null}
      {writes || several ? <Button type="submit" intent="primary" isBusy={isSending} disabled={isEmpty(draft)}>Send answer</Button> : null}
    </form>
  );
}
/** `isOn`: if several can be picked. */
function Option({ label, about, isOn, isBusy, onClick }: AskOption & { isOn: boolean | undefined; isBusy: boolean; onClick: () => void }) {
  return (
    <button type="button" aria-pressed={isOn} disabled={isBusy} onClick={onClick} class={cx(TAP, "flex cursor-pointer touch-manipulation flex-col items-start justify-center rounded-md border px-3 py-2 text-left hover:bg-hover active:bg-active disabled:opacity-50", isOn ? "border-focus bg-selected" : "border-default bg-elevated")}>
      <span class="text-md text-primary">{label}</span>
      {about ? <span class="text-sm text-muted">{about}</span> : null}
    </button>
  );
}

const says = ({ chosen, text }: Draft) => ({ chosen: chosen.map((it) => it.at), ...(text.trim() ? { text: text.trim() } : {}) });

/** What waits for an answer. A yes or no to a command stands in the bar over the page (`Approval`). */
export function Waiting({ row }: { row: AskRow }) {
  const mayAnswer = useMayEver(usePage().core, "ask.answer"), { asked, ask, session, tab } = row, goes = useGoes(session, tab);
  const inBar = useShown((it) => asks(it).some((other) => other.row === row && isInBar(other)));
  if (asked.kind === "question" && mayAnswer)
    return <Question of={{ ask }} asks={asked} send={(page, draft) => page.run("ask.answer", { ask, ...says(draft) })} />;
  if (inBar) return null;
  if (asked.kind === "plugin") return <p class="text-md">{asked.question} · Answer at your Mac.</p>;
  const words = asked.kind === "confirm" ? asked.summary : asked.question;
  return (
    <>
      <p class="whitespace-pre-wrap break-words text-md">{words}</p>
      <There goes={asked.kind === "terminal" && tab ? goes : undefined} />
    </>
  );
}
/** What can't be answered here can be in its terminal, if this browser may go there. */
export function There({ goes }: { goes: (() => void) | undefined }) {
  const host = useHost();
  return goes ? <Button intent="primary" icon="terminal" onClick={goes}>Answer in its terminal</Button> : <p class="text-sm text-muted">Only {host} itself can answer this.</p>;
}

/** What an agent would like to know while it goes on. One that is asked anew is another question, and begins empty. */
export function ActionItems({ tab, shows }: { tab: TabId; shows: AgentTab }) {
  const mayAnswer = useMayEver(usePage().core, "action_item.answer"), { agent } = shows;
  return (
    <>
      {shows.action_items?.map(({ asked, rev, state, free_text }) => mayAnswer ? (
        <Question
          key={`${asked.item} ${rev}`}
          of={{ agent, tab, item: asked.item, rev }}
          asks={{ ...asked, free_text }}
          note={state.state !== "answered" ? undefined : state.held ? "Answered: it goes when the agent is back where it asked" : "Answered: it goes when its turn ends"}
          send={(page, draft) => page.run("action_item.answer", { agent, item: asked.item, rev, ...(draft.changes === undefined ? {} : { changes: draft.changes }), ...says(draft) })}
        />
      ) : <p key={`${asked.item} ${rev}`} class="whitespace-pre-wrap break-words text-md">{asked.question}</p>)}
    </>
  );
}

/** A message to the agent as the user. */
export function Reply({ agent, tab, title }: { agent: AgentId; tab: TabId; title: string }) {
  const message = (text: string) => ({ to: agent as `agt_${string}`, text, wake: true });
  const send = async (page: Page, { text }: Draft) => {
    if (agentTab(page.core.shown.getState().views, tab)?.agent !== agent) return { end: "not_run", why: "changed" } as const;
    const ended = await page.run("agent.send", message(text));
    if (ended.end === "ok" && ended.reply.waits) page.says(`It gets that later: ${ended.reply.waits}`);
    return ended;
  };
  const { draft, set, sends } = useDraft({ agent, tab }, title, send), mayWrite = useMayEver(usePage().core, "agent.send");
  if (!mayWrite) return null;
  return (
    <form class="flex gap-2" onSubmit={(event) => (event.preventDefault(), void sends())}>
      <input class={FIELD} aria-label="Reply" placeholder="Reply…" value={draft.text} onInput={(event) => set({ text: event.currentTarget.value, isSending: false })} />
      <Button key={actionKey(["run", "agent.send", message(draft.text)])} type="submit" intent="primary" icon="send" label="Send reply" isBusy={draft.isSending} disabled={isEmpty(draft)} />
    </form>
  );
}

/** All that the agent in this tab wants to know, or a place to tell it something. `waits`: it is at a question that comes first. */
export function FromAgent({ tab, title, waits }: { tab: TabId; title: string; waits: boolean }) {
  const shows = useViews((views) => agentTab(views, tab)), last = useViews((views) => views.agents?.[shows?.agent!]?.last_message);
  if (!shows) return null;
  return (
    <>
      {last ? <p class="line-clamp-4 whitespace-pre-wrap break-words text-sm text-secondary">{last}</p> : null}
      <ActionItems tab={tab} shows={shows} />
      {waits || shows.action_items?.length ? null : <Reply key={shows.agent} agent={shows.agent} tab={tab} title={title} />}
    </>
  );
}
