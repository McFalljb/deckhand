// The setup checklist, on the first run and by "Set up Deckhand…": which agents are here, what each still
// needs, and the main folder. Nothing in it runs an agent. Install and Update run the command the core has
// for this Mac, in a terminal below the agent; Google's agy has a way of its own, which the core asks about.

import { Button, Icon, IconButton, Input, Row, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { div } from "gpui-kit";
import { Surface, command, toast } from "deckhand";
import { browseButton } from "../modals/folder.js";
import { iconOf, installed, needOf } from "./model.js";

/** @param {string} text */
const small = (text) => Text.new(text).size("sm").ink("muted").wrap();

/** As high as the terminal of an install: a dozen lines. */
const TERMINAL = 220;

/**
 * Has the core install or update an agent, or closes what that said. It runs nothing but its own command for
 * this agent: another one is refused. The core itself says why, so nothing is said of it here.
 */
const install = (asked) => void command(/** @type {any} */ ({ type: "harness_install", ...asked }));

/** The terminal of the install, or of the last one until it is closed. */
function running({ term_id, status, code }) {
  const said = { running: "Running. Answer it here, or press Control-C to stop it.", done: "Finished." }[status] ?? `It failed${code ? ` with exit code ${code}` : ""}. The output says why.`;
  return Stack.new()
    .spacing("xs")
    .child(div().h(TERMINAL).w_full().child(Surface.new(`install-${term_id}`, { kind: "terminal", tab: term_id })))
    .child(
      Row.new()
        .spacing("sm")
        .child(Text.new(said).size("sm").ink(status === "failed" ? "danger" : "secondary").wrap().flex_1().min_w_0())
        .child(Button.new("setup-run-close").label("Close output").size("sm").variant("ghost").disabled(status === "running").on_click(() => install({ item: "", dismiss: true }))),
    );
}

function agent(view, one) {
  const { id } = one;
  const need = needOf(one);
  const run = view.run.value;
  const mine = run.item === id;
  // as the core would do it for the way it was installed here; before it says so, the way of its maker
  const plan = view.plan.find((it) => it.id === id && it.command);
  const words = plan?.command ?? need?.command;
  const update = one.installed === true;
  const runs = Boolean(need?.command && plan?.runnable);
  const copy = () => (view.cx.write_to_clipboard(words), toast("Copied: run it in a terminal, then Check again"));
  const row = Row.new()
    .align("start")
    .spacing("sm")
    .child(Icon.new(iconOf(id)))
    .child(
      Stack.new()
        .flex_1()
        .min_w_0()
        .child(Text.new(one.name || id))
        .when(Boolean(need?.text) && !(runs && !update), (it) => it.child(small(need?.text ?? "")))
        .when(Boolean(need?.command), (it) => it.child(Text.new(words).size("sm").ink("muted").mono().truncate())),
    )
    .child(StatusPill.new(...installed(one)))
    .when(Boolean(need?.installs), (it) => it.child(Button.new(`setup-install-${id}`).label("Install agy…").size("sm").on_click(() => void view.send({ type: "install_agy" }))))
    .when(runs, (it) =>
      it
        .child(IconButton.new(`setup-copy-${id}`, "copy", "Copy command").size("sm").on_click(copy))
        .child(
          Button.new(`setup-run-${id}`)
            .label(update ? "Update" : "Install")
            .size("sm")
            .loading(mine && run.status === "running")
            .disabled(run.status === "running")
            .on_click(() => install({ item: id, command: plan.command })),
        ),
    )
    .when(Boolean(need?.command) && !runs, (it) => it.child(Button.new(`setup-copy-${id}`).label(update ? "Copy update command" : "Copy install command").size("sm").on_click(copy)));
  return mine && run.term_id ? Stack.new().spacing("xs").child(row).child(running(run)) : row;
}

export function agents(view) {
  const all = view.settings.value.harnesses ?? [];
  return Section.new("Agents on this Mac")
    .spacing("sm")
    .action(Button.new("setup-check").label("Check again").icon("refresh-cw").size("sm").variant("ghost").on_click(() => view.checkAgain()))
    .children(all.map((one) => agent(view, one)))
    .when(all.length === 0, (section) => section.child(small("Looking for them…")));
}

export function mainFolder(view) {
  const typed = view.mainFolder.value().trim();
  const { home } = view.settings.value;
  return Stack.new()
    .spacing("xs")
    .child(Text.new("Main folder").weight("medium"))
    .child(
      Row.new()
        .spacing("sm")
        .child(Input.new(view.mainFolder).label("Main folder").flex_1().min_w_0())
        .child(browseButton("setup-browse", (path) => view.mainFolder.set_value(path)))
        .child(Button.new("setup-main-folder").label(home ? "Change" : "Use folder").disabled(typed === "" || typed === home).on_click(() => void view.useMainFolder(typed))),
    )
    .child(small(home ? `Now ${home}. Nothing is moved when you change it.` : "Deckhand keeps jobs, memory, Atlas and chats in it. It is made if it is not there."));
}
