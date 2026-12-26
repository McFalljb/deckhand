// Closing a tab or a session. Nothing goes with it that the user didn't agree to: first all that they typed goes to the core, and
// what the core then says would be lost, they decide about. It is asked for one kind after the other, so this goes round until the
// core has no question left. (What runs in it the core asks about by itself, as before any command.)

import type { Core } from "../../net/core.ts";
import type { CommentsFate, DocDecision, DocRow, SessionId, TabId, Views } from "../../net/protocol.ts";
import type { Ended } from "../../net/requests.ts";
import { Documents } from "../doc/documents.ts";
import { rowsOf } from "./select.ts";

export type Closes = { readonly tab: TabId } | { readonly session: SessionId };
interface Decided {
  readonly comments?: CommentsFate;
  readonly unsaved?: DocDecision[];
}
/** What the user is asked before it closes, and what they decided already. `docs`: with the revision that they are asked about. */
export interface Asks {
  readonly closes: Closes;
  readonly decided: Decided;
  readonly about: { readonly is: "comments" } | { readonly is: "unsaved"; readonly docs: readonly DocRow[] };
}
export type Closed = { readonly is: "ended"; readonly ended: Ended } | { readonly is: "unsent" } | { readonly is: "asks"; readonly asks: Asks };

const tabsIn = ({ sessions }: Views, closes: Closes): readonly TabId[] => ("tab" in closes ? [closes.tab] : (sessions?.[closes.session]?.tabs ?? []));
/** Documents that no other tab shows, with text that isn't in their files. */
const unsavedIn = (views: Views, tabs: readonly TabId[]): DocRow[] =>
  rowsOf(views.docs).filter((it) => it.saved !== it.rev && it.tabs.length > 0 && it.tabs.every((tab) => tabs.includes(tab)));

/** Whether what was begun now still goes on in the same store: in another one the same id is something else. */
export function sameStore(core: Core): () => boolean {
  const epoch = () => core.shown.getState().welcome?.store_epoch, begun = epoch();
  return () => epoch() === begun;
}
export async function close(core: Core, closes: Closes, decided: Decided = {}): Promise<Closed> {
  const views = () => core.shown.getState().views, documents = Documents.get(core), isSame = sameStore(core);
  const settled = await Promise.all(tabsIn(views(), closes).map((tab) => documents.settled(tab)));
  if (!isSame()) return { is: "ended", ended: { end: "not_run", why: "changed" } };
  if (settled.includes(false)) return { is: "unsent" };
  const ended: Ended = "tab" in closes ? await core.run("tab.close", { ...closes, ...decided }) : await core.run("session.close", { ...closes, ...decided });
  const code = ended.end === "refused" ? ended.refusal.code : null;
  if (code === "unsent_comments") return { is: "asks", asks: { closes, decided, about: { is: "comments" } } };
  const docs = code === "unsaved_changes" ? unsavedIn(views(), tabsIn(views(), closes)) : [];
  return docs.length ? { is: "asks", asks: { closes, decided, about: { is: "unsaved", docs } } } : { is: "ended", ended };
}
