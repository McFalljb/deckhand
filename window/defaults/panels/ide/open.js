// Opening a file of the project, in front or beside the one that is there.
import { setUi, store } from "deckhand";
import { sessionOn } from "./model.js";

/**
 * Opens a file; `aside`: in the pane beside the one with the keyboard, which is made when there is none.
 * @param {typeof import("./send.js").send} send
 * @param {import("../../lib/protocol.gen.js").FileOpen} file
 */
export async function openFile(send, file, aside = false) {
  const state = store.getState();
  if (state.ui.ide_commit) setUi({ ide_commit: null });
  const session = sessionOn(state);
  const layout = state.views.panes?.[session]?.files;
  const answer = await send({ type: "file.open", ...file });
  if (!aside || answer.end !== "ok" || !session || sessionOn(store.getState()) !== session) return answer;
  const { tab } = answer.reply;
  const panes = layout?.nodes.filter((node) => node.kind === "pane") ?? [];
  if (panes.some((node) => node.pane !== layout.focused && node.tabs.includes(tab))) return answer;
  const at = panes.findIndex((one) => one.pane === layout.focused);
  const beside = panes.length > 1 ? panes[at + 1] ?? panes[at - 1] : null;
  if (beside) await send({ type: "tab.move", tab, pane: beside.pane });
  else if (panes.some((pane) => pane.tabs.some((id) => id !== tab))) await send({ type: "pane.split", direction: "right", content: { move: tab } });
  return answer;
}
