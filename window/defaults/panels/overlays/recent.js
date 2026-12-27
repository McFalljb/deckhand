// The list of ⌃Tab: the tabs of the session on screen, the one used last first, while ⌃ is held. The window hears
// the keys, keeps the order (`window/src/recent_tabs.rs`) and goes to the one chosen; this only shows where it is.

import { HeldList, Icon, Row, Text } from "deckhand-ui";
import { harnessIcon } from "../../lib/words.js";

/** How many tabs its list shows at most: those around the one it is at. */
const SWITCHER_MAX = 12;

const ICONS = { shell: "terminal", changes: "replace", browser: "browser", app: "app-tab", atlas: "layout-dashboard" };
const DOC_ICONS = { editor: "file", page: "book-open", image: "eye", diff: "replace" };
/** What a tab wants of the user. @type {Record<string, { icon: string, ink: "warning" | "danger" | "info", text: string }>} */
const MARKS = {
  waiting: { icon: "circle-alert", ink: "warning", text: "waiting for you" },
  error: { icon: "triangle-alert", ink: "danger", text: "stopped with an error" },
  question: { icon: "info", ink: "warning", text: "asked a question" },
  unseen: { icon: "bell", ink: "info", text: "finished, unread" },
};

/** @param {import("../../lib/store.js").PanelViews} views @param {import("../../lib/protocol.gen.js").TabRow} tab */
function drawn({ agents, docs }, { title, mark, shows }) {
  const doc = shows.kind === "doc" ? docs?.[shows.doc] : undefined;
  const icon = shows.kind === "agent" ? harnessIcon(agents?.[shows.agent]?.harness) : shows.kind === "doc" ? DOC_ICONS[shows.view] : ICONS[shows.kind];
  return { icon, title, unsaved: doc !== undefined && doc.saved !== doc.rev, mark: MARKS[mark] };
}

/**
 * The tabs of `ui.tab_switcher`, `{ tabs, at }`, which the window sets while ⌃ is held: their ids, the one used last
 * first, and which of them is chosen when ⌃ is let go of. Null while there is no list.
 * @param {import("../../lib/store.js").DeckhandState} s
 */
export function switcherOf({ ui, views }) {
  const { tabs, at } = /** @type {{ tabs?: string[], at?: number }} */ (ui.tab_switcher ?? {});
  if (!tabs?.length) return null;
  const from = Math.max(0, Math.min(at - Math.floor(SWITCHER_MAX / 2), tabs.length - SWITCHER_MAX));
  return tabs.slice(from, from + SWITCHER_MAX).flatMap((id, i) => {
    const tab = views.tabs?.[id];
    return tab ? [{ ...drawn(views, tab), chosen: from + i === at }] : [];
  });
}

/** The list itself. An unsaved file and what a tab wants of the user are marked as in the strip of tabs. @param {ReturnType<typeof switcherOf>} rows */
export function switcher(rows) {
  const list = HeldList.new("Tabs, the last used first").open(true);
  for (const { icon, title, unsaved, mark, chosen } of rows) {
    const row = Row.new()
      .spacing("sm")
      .child(Icon.new(icon).size("sm").ink(chosen ? "accent" : "muted"))
      .child(Text.new(title).flex_1().min_w_0().truncate())
      .when(unsaved, (it) => it.child(Text.new("Unsaved").size("sm").ink("muted").flex_none()))
      .when(mark !== undefined, (it) => it.child(Icon.new(mark.icon).size("sm").ink(mark.ink)));
    list.option([title, unsaved && "unsaved changes", mark?.text].filter(Boolean).join(", "), row, chosen);
  }
  return list;
}
