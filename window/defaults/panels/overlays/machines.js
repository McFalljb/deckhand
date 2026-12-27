// What can be done with a machine, by how the core says it is, and what is asked for it first. Of the Machines window
// (`modals/machines.js`) and of the palette, which has the rows of each machine.

import { isOffline } from "../modals/parts.js";
import { pageOf } from "../sidebar/model.js";

/** @typedef {import("./model.js").Item} Item */
/** @typedef {import("../../lib/store.js").PanelCommand} Request */
/** @typedef {import("../../lib/protocol.gen.js").MachineRow} MachineRow */
/** @typedef {import("../../lib/protocol.gen.js").MachineState} MachineState */
/** @typedef {Pick<import("../../lib/store.js").PanelViews, "settings" | "workspaces">} Views */
/** What needs the user's yes, in words of its own. @typedef {{ title: string, message: string, yes: string, command: Request }} Sure */
/** One field, and what is sent of it, or what is wrong with that. @typedef {{ title: string, label: string, submit: string, value?: string, help?: string, make: (text: string) => Request | string, then?: () => void }} Asked */

/** The words for what brings a machine back. The rest of a machine is in the Machines window. */
const BACK = { connect: "Connect to", login: "Log in to" };
/** Which of them it is. @type {Partial<Record<MachineState, keyof typeof BACK>>} */
const NEEDS = { offline: "connect", stale: "connect", refused: "connect", needs_login: "login" };

/** @param {MachineRow} one @returns {Request} */
export const connect = ({ machine }) => ({ type: "machine.connect", machine });

/**
 * What is said before a machine is paired again over ssh, whatever its button is called: the key it was known by is replaced
 * with the one it shows then. The core's words for what is wrong (`problem`) are to be read, and nothing goes by them.
 * @param {MachineRow} one @returns {Sure}
 */
export const repair = ({ machine, name, address, state }) => ({
  title: `Pair ${name} again and replace its key?`,
  message: [
    state === "refused" && `${name} and this Mac did not accept each other. Its key may have changed: then this can be another computer that answers at its address.`,
    `Deckhand signs in to ${address ?? name} over ssh, and installs itself there if it has to. It then trusts the key that computer shows now, in place of the one ${name} was paired with.`,
    state === "refused" ? "Go on only if you know why, for example because you set it up anew." : "If it has another key than before, go on only if you know why.",
  ].filter(Boolean).join(" "),
  yes: "Replace key",
  command: { type: "machine.repair", machine },
});

/** The machine a question to pair it again is about, as it is now. None once it is gone or machines are off: then nothing is asked. @param {Views} v @param {MachineRow["machine"] | ""} id */
export const repairable = ({ settings, workspaces }, id) => (settings?.machines_on ? workspaces?.machines.find(({ machine }) => machine === id) : undefined);

/** A page that machine serves: the core opens it in a tab, and its address is not one of this Mac's. @param {MachineRow} one @param {() => void} [then] @returns {Asked} */
export const openPage = ({ machine, name }, then) => ({
  title: `Open web page on ${name}`, label: "Port", submit: "Open page", help: "A port or a port and a path, as 3000/docs.", then,
  make: (text) => {
    const page = pageOf(text);
    return page ? { type: "machine.open_page", machine, port: page.port, ...(page.path && { path: page.path }) } : "Enter a port from 1 to 65535, and a path after it if you want one.";
  },
});

/** @param {MachineRow} one @returns {Asked} */
export const rename = ({ machine, name }) => ({ title: `Rename ${name}`, label: "Machine name", submit: "Rename", value: name, make: (text) => ({ type: "machine.rename", machine, name: text }) });

/** @param {MachineRow} one @returns {Asked} */
const addFolder = ({ machine, name }) => ({ title: `Add folder on ${name}`, label: "Folder", submit: "Add folder", help: "Its full path, or ~/folder.", make: (folder) => (/^(\/|~(\/|$))/.test(folder) ? { type: "project.add", what: { kind: "folder", folder, machine } } : "Enter its full path, from its first /, or ~/ and a path.") });

/** The palette's rows: each what it does, or what is asked for first. Only what can be sent now. @param {import("../../lib/store.js").DeckhandState} s */
export function machineRows(s) {
  const { workspaces, actions, settings } = s.views;
  if (isOffline(s) || !settings?.machines_on) return [];
  return (workspaces?.machines ?? []).flatMap((one) => {
    const [needs, online] = [NEEDS[one.state], one.state === "online"];
    /** @type {([string, string, { command?: Request, repair?: MachineRow["machine"], ask?: Asked }, Request["type"]] | false)[]} */
    const rows = [
      needs !== undefined && ["back", BACK[needs], needs === "login" ? { repair: one.machine } : { command: connect(one) }, needs === "login" ? "machine.repair" : "machine.connect"],
      online && ["page", "Open web page on", { ask: openPage(one) }, "machine.open_page"],
      online && ["folder", "Add folder on", { ask: addFolder(one) }, "project.add"],
      ["remove", "Remove machine", { command: { type: "machine.remove", machine: one.machine } }, "machine.remove"],
    ];
    return rows.flatMap((row) => (row && (actions?.can.includes(row[3]) ?? true) ? [{ id: `machine-${row[0]}:${one.machine}`, label: `${row[1]} ${one.name}`, section: "Machines", does: row[2] }] : []));
  });
}
