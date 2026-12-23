// Opening a file of the project, in front or beside the one that is there.

import { setUi } from "deckhand";
import { store } from "../../lib/store.js";

/**
 * Opens a file; `aside`: in the pane beside the one with the keyboard, which is made when there is none.
 * @param {(request: any) => Promise<any>} send
 * @param {{ path: string, line?: number, col?: number, preview?: boolean }} file
 */
export async function openFile(send, file, aside = false) {
  if (store.getState().ui?.ide_commit) setUi({ ide_commit: null }); // it is over the tabs
  const { desk, panes, tabs } = /** @type {any} */ (store.getState());
  const answer = await send({ type: "open_file", ...file });
  if (!aside || !answer.ok) return answer;
  const session = desk.current_session;
  const tab_id = answer.created_id;
  // (in a session of its own, it is beside nothing)
  if (store.getState().desk.current_session !== session) return answer;
  const { panes: there = [], focused } = panes?.sessions?.find((one) => one.session === session)?.ide ?? {};
  const was = (tabs?.items ?? []).find((tab) => tab.id === tab_id);
  if (there.length > 1 && was?.pane && was.pane !== focused) return answer; // it was open beside
  const at = there.findIndex((one) => one.id === focused);
  const beside = there.length > 1 ? there[at + 1] ?? there[at - 1] : null;
  if (beside) await send({ type: "move_tab", tab_id, pane: beside.id });
  // with no other file open it is the only one: there is nothing to be beside
  else if ((tabs?.items ?? []).some((tab) => tab.session === session && tab.set === "ide" && tab.id !== tab_id)) await send({ type: "split_pane", direction: "right", tab_id });
  return answer;
}
