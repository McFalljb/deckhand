// The setup checklist, on the first run and by "Set up Deckhand…": which agents are here, what each still
// needs, and the main folder. Nothing in it runs an agent, and only Google's agy is installed from here: the
// core asks first. The others are a command to run in a terminal.

import { Button, Icon, Input, Row, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { toast } from "deckhand";
import { browseButton } from "../modals/folder.js";
import { iconOf, installed, needOf } from "./model.js";

/** @param {string} text */
const small = (text) => Text.new(text).size("sm").ink("muted").wrap();

/** Copies how to install or update an agent: as the core would do it for the way it was installed, when it says so. */
async function copyCommand(view, one, command) {
  let found = command;
  if (one.state === "too_old") {
    const { data } = await view.send({ type: "get_state" });
    found = data?.focus?.agents?.find(({ id }) => id === one.id)?.command || command;
  }
  view.cx.write_to_clipboard(found);
  toast("Copied: run it in a terminal, then Check again");
}

function agent(view, one) {
  const name = one.name || one.id;
  const need = needOf(one);
  return Row.new()
    .align("start")
    .spacing("sm")
    .child(Icon.new(iconOf(one.id)))
    .child(
      Stack.new()
        .flex_1()
        .min_w_0()
        .child(Text.new(name))
        .when(Boolean(need?.text), (it) => it.child(small(need?.text ?? "")))
        .when(Boolean(need?.command), (it) => it.child(Text.new(need?.command ?? "").size("sm").ink("muted").mono().truncate())),
    )
    .child(StatusPill.new(...installed(one)))
    .when(Boolean(need?.installs), (it) => it.child(Button.new(`setup-install-${one.id}`).label("Install agy…").size("sm").on_click(() => void view.send({ type: "install_agy" }))))
    .when(Boolean(need?.command), (it) => it.child(Button.new(`setup-copy-${one.id}`).label(one.installed ? "Copy update command" : "Copy install command").size("sm").on_click(() => void copyCommand(view, one, need?.command ?? ""))));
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
  const { path, why } = view.offeredFolder;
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
    .when(Boolean(why) && typed === path, (it) => it.child(small(`Found: ${why}.`)))
    .child(small(home ? `Now ${home}. Nothing is moved when you change it.` : "Deckhand keeps jobs, memory, Atlas and chats in it. It is made if it is not there."));
}
