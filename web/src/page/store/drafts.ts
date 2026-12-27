// What the user typed or picked for somebody who asks, or for an agent, and that isn't sent. It is here and not in the screens, for
// those come and go: a question can be answered elsewhere, or be another one, while the user still types. The text then stays on
// the page (`Kept`) until they say that they don't need it. It never goes to another question than the one it was typed for.

import type { StoreApi } from "zustand/vanilla";
import { createStore } from "zustand/vanilla";
import type { AgentId, AskId, TabId, Views } from "../../net/protocol.ts";

/** What it is for. `rev`: of the action item that the user read. `terminal`: the tab that has it. */
export type For = { readonly terminal: TabId } | { readonly ask: AskId } | { readonly agent: AgentId; readonly tab: TabId; readonly item: string; readonly rev: number } | { readonly agent: AgentId; readonly tab: TabId };
export interface Draft {
  readonly of: For;
  /** What the user knows that by. */
  readonly title: string;
  /** The options picked, by their places in the question: two can say the same. */
  readonly chosen: readonly { readonly at: number; readonly label: string }[];
  readonly text: string;
  /** The answer that this one takes the place of: the one there was when the user began, whatever there is by now. */
  readonly changes?: number;
  /** This exact draft is on its way. */
  readonly isSending: boolean;
  /** It was on its way as it is now, and nobody knows whether it came. */
  readonly mayBeSent: boolean;
  /** The core lost its store, and its ids are others now. */
  readonly isOver: boolean;
}
export type Drafts = StoreApi<ReadonlyMap<string, Draft>>;
export const newDrafts = (): Drafts => createStore<ReadonlyMap<string, Draft>>(() => new Map());

export const keyOf = (of: For): string => ("ask" in of ? of.ask : "terminal" in of ? of.terminal : "item" in of ? `${of.agent} ${of.rev} ${of.item}` : of.agent);
export const isEmpty = ({ chosen, text }: Draft): boolean => !chosen.length && !text.trim();
export function change(drafts: Drafts, key: string, to: Draft | null): void {
  const all = new Map(drafts.getState());
  if (to && (to.isSending || !isEmpty(to))) all.set(key, to);
  else all.delete(key);
  drafts.setState(all, true);
}
let overs = 0;
/** Nobody asks for any of them any more. Whoever has the same id later is somebody else. */
export function allOver(drafts: Drafts): void {
  drafts.setState(new Map([...drafts.getState()].map(([key, it]) => (it.isOver ? [key, it] : [`${key} over ${++overs}`, { ...it, isSending: false, mayBeSent: it.isSending || it.mayBeSent, isOver: true }]))), true);
}

/** The agent in that tab, if it is still that one. */
const shownFor = ({ tabs }: Views, of: { readonly agent: AgentId; readonly tab: TabId }) => {
  const shows = tabs?.[of.tab]?.shows;
  return shows?.kind === "agent" && shows.agent === of.agent ? shows : undefined;
};
const itemFor = (views: Views, of: Extract<For, { readonly item: string }>) => shownFor(views, of)?.action_items?.find(({ asked, rev }) => asked.item === of.item && rev === of.rev);
/** The revision of the answer that there is now to what this is for. */
export function answerNow(views: Views, of: For): number | undefined {
  const state = "item" in of ? itemFor(views, of)?.state : undefined;
  return state?.state === "answered" ? state.rev : undefined;
}
/** Whether the page still has the place where it was typed. */
function isAsked(views: Views, of: For): boolean {
  const { confirmations, tabs, attention } = views;
  if ("ask" in of) return confirmations?.[of.ask] !== undefined;
  if ("terminal" in of) return tabs?.[of.terminal] !== undefined;
  if ("item" in of) return itemFor(views, of) !== undefined;
  if (views.chat?.[of.agent]) return Object.values(tabs ?? {}).some((it) => it?.shows.kind === "agent" && it.shows.agent === of.agent);
  return shownFor(views, of) !== undefined && (attention?.rows.some((it) => it.tab === of.tab) ?? false);
}
/** Those without a place. */
export const kept = (drafts: ReadonlyMap<string, Draft>, views: Views): string[] =>
  [...drafts].flatMap(([key, it]) => (!isEmpty(it) && !it.isSending && (it.isOver || !isAsked(views, it.of)) ? [key] : []));
