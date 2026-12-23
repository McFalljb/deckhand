// The palette's rows of each machine. Apart from `model.js`, which the sidebar's menus are made with.

import { machinePage, newFolder } from "../sidebar/menus.js";
import { machineCommand } from "../sidebar/model.js";

/** The words for what brings a machine back, by the core's word for it. The rest of a machine is in the Machines window. */
const BACK = { Connect: "Connect to", "Take back": "Take back", "Log in…": "Log in to" };

/** What is done with each machine: the row, and the command or what is asked for first. @param {{ workspaces: any }} state */
export const machineRows = ({ workspaces: { machines, allowed } }) =>
  (machines ?? []).flatMap((one) => {
    const back = BACK[one.action] && machineCommand(one);
    const online = one.status === "online";
    return [
      back && ["back", BACK[one.action], { command: back }],
      online && ["page", "Open web page on", { ask: machinePage(one) }, "machine_open_page"],
      online && one.hub_add_project && ["folder", "Add folder on", { ask: newFolder(one) }, "add_project"],
      ["remove", "Remove machine", { command: { type: "machine_remove", no: one.no } }],
    ]
      .filter((row) => row && allowed?.[row[3] ?? row[2].command.type] !== false)
      .map(([what, words, does]) => ({ id: `machine-${what}:${one.no}`, label: `${words} ${one.name}`, section: "Machines", does }));
  });
