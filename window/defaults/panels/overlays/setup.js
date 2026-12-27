// The setup checklist, on the first run and by "Set up Deckhand…": which agents are here, what each still
// needs, and the main folder. Nothing in it runs an agent. Install and Update run the command the core has
// for this Mac, in a terminal below the agent.

import { Button, Icon, IconButton, Input, Row, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { div } from "gpui-kit";
import { Surface, toast } from "deckhand";
import { browseButton } from "../modals/folder.js";
import { harnessIcon } from "../../lib/words.js";
import { installed } from "./model.js";

/** @typedef {import("./main.js").default} Overlays */
/** @typedef {import("../../lib/protocol.gen.js").TabId} TabId */
/** The install, or the last one until it is closed: whose it is, its tab, and how it is. @typedef {{ harness: string, tab: TabId, status: "running" | "done" | "failed", code: number }} Run */

const small = (/** @type {string} */ text) => Text.new(text).size("sm").ink("muted").wrap();

/** The core takes a folder of its own by its whole path; nothing typed is no wrong one. @param {string} path */
export const isWhole = (path) => path === "" || path.startsWith("/");

/** As high as the terminal of an install: a dozen lines. */
const TERMINAL = 220;

/** What `ui.setup_run` started, by its tab. Null: nothing, or its tab is gone. @param {import("../../lib/store.js").DeckhandState} s @returns {Run | null} */
export function runOf({ ui, views }) {
  const { harness, tab } = /** @type {{ harness?: string, tab?: TabId }} */ (views.start?.installer ?? ui.setup_run ?? {});
  const shows = views.tabs?.[tab]?.shows;
  if (shows?.kind !== "shell") return null;
  const code = shows.exit && "code" in shows.exit ? shows.exit.code : 0;
  return { harness, tab, code, status: shows.state !== "exited" ? "running" : shows.exit && "code" in shows.exit && code === 0 ? "done" : "failed" };
}

/** Its terminal. @param {Overlays} view @param {Run} run */
function running(view, { harness, tab, status, code }) {
  const said = { running: "Running. Setup stays open until it ends: answer it here, or press Control-C to stop it.", done: "Finished." }[status] ?? `It failed${code ? ` with exit code ${code}` : ""}. The output says why.`;
  return Stack.new()
    .spacing("xs")
    .child(div().h(TERMINAL).w_full().child(Surface.new(`install-${tab}`, { kind: "terminal", tab })))
    .child(
      Row.new()
        .spacing("sm")
        .child(Text.new(said).size("sm").ink(status === "failed" ? "danger" : "secondary").wrap().flex_1().min_w_0())
        .child(Button.new("setup-run-close").label("Close output").size("sm").variant("ghost").disabled(status === "running" || view.offline.value).on_click(() => void view.install({ harness, action: "dismiss", tab }))),
    );
}

/** @param {Overlays} view @param {import("../../lib/protocol.gen.js").StartRow} one */
function agent(view, one) {
  const { harness: id, name, needs, install } = one;
  const run = view.run.value;
  const mine = run?.harness === id;
  const update = install?.update === true;
  const runs = install?.runs_here === true;
  const copy = () => (view.cx.write_to_clipboard(install.command), toast("Copied: run it in a terminal, then Check again"));
  const row = Row.new()
    .align("start")
    .spacing("sm")
    .child(Icon.new(harnessIcon(id)))
    .child(
      Stack.new()
        .flex_1()
        .min_w_0()
        .child(Text.new(name))
        .when(needs !== undefined, (it) => it.child(small(needs)))
        .when(!!install?.copy, (it) => it.child(small(`Copy: ${install.copy}`)))
        .when(install !== undefined, (it) => it.child(Text.new(install.command).size("sm").ink("muted").mono().wrap())),
    )
    .child(StatusPill.new(...installed(one, view.versions.value?.[id])))
    .when(runs, (it) =>
      it
        .child(IconButton.new(`setup-copy-${id}`, "copy", "Copy command").size("sm").on_click(copy))
        .child(
          Button.new(`setup-run-${id}`)
            .label(update ? "Update" : "Install")
            .size("sm")
            .loading(mine && view.installs())
            .disabled(view.installs() || view.offline.value)
            .on_click(() => void view.install({ harness: id, action: update ? "update" : "install", item: install.item, target: install.target, command: install.command })),
        ),
    )
    .when(install !== undefined && !runs, (it) => it.child(Button.new(`setup-copy-${id}`).label(update ? "Copy update command" : "Copy install command").size("sm").on_click(copy)));
  return mine ? Stack.new().spacing("xs").child(row).child(running(view, run)) : row;
}

/** @param {Overlays} view */
export function agents(view) {
  const all = view.starts.value?.everywhere ?? [];
  return Section.new("Agents on this Mac")
    .spacing("sm")
    .action(Button.new("setup-check").label("Check again").icon("refresh-cw").size("sm").variant("ghost").disabled(view.offline.value).on_click(() => void view.checkAgain()))
    .children(all.map((one) => agent(view, one)))
    .when(all.length === 0, (section) => section.child(small("Looking for them…")));
}

/** @param {Overlays} view */
export function mainFolder(view) {
  const typed = view.mainFolder.value().trim();
  const home = view.home.value;
  const { path, why } = view.offeredFolder;
  return Stack.new()
    .spacing("xs")
    .child(Text.new("Main folder").weight("medium"))
    .child(
      Row.new()
        .spacing("sm")
        .child(Input.new(view.mainFolder).label("Main folder").flex_1().min_w_0())
        .child(browseButton("setup-browse", (path) => view.mainFolder.set_value(path)))
        .child(Button.new("setup-main-folder").label(home ? "Change" : "Use folder").disabled(view.offline.value || typed === "" || typed === home || !isWhole(typed) || !isWhole(view.chatsFolder.value().trim()) || view.installs()).on_click(() => void view.useMainFolder(typed))),
    )
    .child(Input.new(view.chatsFolder).label("Chats folder (blank: chats inside Main)"))
    .when(Boolean(why) && typed === path, (it) => it.child(small(`Found: ${why}.`)))
    .when(!isWhole(typed), (it) => it.child(Text.new("Write its whole path, from the first /.").size("sm").ink("warning").wrap()))
    .child(small(home ? `Now ${home}. Nothing is moved when you change it.` : "Deckhand keeps jobs, memory, Atlas and chats in it. It is made if it is not there."));
}
