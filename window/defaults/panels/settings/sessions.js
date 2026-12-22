// Sessions & Files: what is kept, where Deckhand keeps it, the agents' own files, and what puts things right.

import { Text } from "deckhand-ui";
import { FILES, openFile } from "./files.js";
import { facts, harnessName, titled } from "./model.js";
import { beside, button, group, line, pill, row, said, spot, wide } from "./parts.js";
import { setting } from "./switches.js";

/** The folders in the main one: what each is for. */
const FOLDERS = { jobs: "Schedules and their runs", memory: "What agents write down for later", atlas: "Atlas's prompt", chats: "Where chats run" };

const askPage = (v, cx) =>
  v.ask(cx, {
    title: "Open a browser tab",
    submit: "Open tab",
    fields: [{ key: "url", label: "Web address", hint: "Leave it empty for a blank page.", optional: true }],
    run: ({ url }) => ({ type: "browser_open", url: url || "about:blank" }),
    then: () => v.leave(),
  });

const askApp = (v, cx) =>
  v.ask(cx, {
    title: "Open an app tab",
    submit: "Open tab",
    fields: [{ key: "name", label: "App", hint: "The name the project declares it by." }],
    run: ({ name }) => ({ type: "new_app_tab", name }),
    then: () => v.leave(),
  });

const askMainFolder = (v, cx) => {
  const before = v.item("main_folder").value ?? "";
  v.ask(cx, {
    title: "Main folder",
    description: "Jobs, memory, Atlas and chats live here. Nothing is moved from the folder before.",
    submit: "Use folder",
    fields: [
      { key: "path", label: "Path", hint: "Absolute, or from ~/. Leave it empty to have none.", value: before, optional: true },
      { key: "create", label: "If it is not there", kind: "choice", value: "no", options: [["no", "Say so"], ["yes", "Make it"]] },
    ],
    run: ({ path, create }) => ({ type: "set_home_dir", path, create: create === "yes" }),
    then: (_, cx) => v.set(cx, { formerHome: before }),
  });
};

const askFolder = (v, cx, kind, path) =>
  v.ask(cx, {
    title: `${titled(kind)} folder`,
    description: `${FOLDERS[kind]}. What is in the old one stays there.`,
    submit: "Use folder",
    fields: [{ key: "path", label: "Path", hint: "Absolute, or from ~/.", value: path }],
    run: ({ path }) => ({ type: "set_folder", kind, path }),
  });

/** A folder in the main one: where it is now, and whether that is the default. */
function folder(v, kind) {
  const { path = "", custom = false } = v.core?.settings?.folders?.[kind] ?? {};
  const id = `folder-${kind}`;
  const known = v.core?.settings !== undefined;
  const quiet = /** @type {const} */ ({ variant: "ghost" });
  const one = row(
    id,
    titled(kind),
    known ? facts(FOLDERS[kind], path || "Choose a main folder first") : FOLDERS[kind],
    beside(
      known && pill(custom ? ["info", "Custom"] : ["neutral", "Default"]),
      path && button(`${id}-reveal`, "Reveal", (cx) => v.do(cx, { type: "reveal_in_finder", path }), quiet),
      custom && button(`${id}-reset`, "Reset", (cx) => v.do(cx, { type: "set_folder", kind, path: "" }), quiet),
      button(`${id}-change`, "Change…", (cx) => askFolder(v, cx, kind, custom ? path : "")),
    ),
  );
  return kind === "chats" ? spot("chats_dir", one) : kind === "jobs" ? spot("subfolders", one) : one;
}

function folders(v) {
  const main = v.item("main_folder").value;
  const former = v.formerHome !== main && v.formerHome;
  return group(
    "Folders",
    "Each is in the main folder unless you say otherwise.",
    row(
      "main_folder",
      "Main folder",
      main || "Not set. Jobs, memory, Atlas and chats live in it.",
      beside(
        main && button("main-folder-reveal", "Reveal", (cx) => v.do(cx, { type: "reveal_in_finder", path: main }), { variant: "ghost" }),
        button("main-folder-change", main ? "Change…" : "Choose…", (cx) => askMainFolder(v, cx)),
      ),
    ),
    former && row("main-folder-former", "Your previous main folder", `${former} is as it was: nothing was moved.`, button("main-folder-former-reveal", "Reveal", (cx) => v.do(cx, { type: "reveal_in_finder", path: former }), { variant: "ghost" })),
    v.core?.error && said(v.core.error, "danger"),
    Object.keys(FOLDERS).map((kind) => folder(v, kind)),
  );
}

export const sessions = (v) => [
  group(
    "Sessions",
    "",
    setting(v, "keep_sessions"),
    setting(v, "tidy_projects"),
    row("open-page", "Browser tab", "", button("open-page-go", "Open a page…", (cx) => askPage(v, cx))),
    row("open-app", "App tab", "An app the project on screen declares.", button("open-app-go", "Open an app…", (cx) => askApp(v, cx))),
  ),
  folders(v),
  group(
    "Agents' own files",
    "For every project. Each opens in an editor tab. Project Settings has the ones of a project.",
    FILES.map((file) => row(file.id, `${harnessName(file.harness)}: ${file.name}`, file.hint, button(`${file.id}-open`, "Edit", (cx) => openFile(v, cx, file.path(v)), { variant: "ghost" }))),
  ),
  group(
    "Set up and repair",
    "",
    row("setup", "Set up Deckhand", "Coding agents, main folder, chats.", button("setup-open", "Set up…", (cx) => v.do(cx, { type: "setup_sheet", open: true }, () => v.leave()))),
    row("rescan", "Rescan sessions", "Looks for projects, sessions and accounts again.", button("rescan-go", "Rescan", (cx) => v.do(cx, { type: "rescan" }))),
    row("refresh_shell_env", "Refresh the shell environment", "Your login shell's PATH and variables, for new tabs.", button("shell-env-go", "Refresh", (cx) => v.do(cx, { type: "refresh_shell_env" }))),
    row("reload_all_pi", "Reload all pi tabs", "pi reads its settings again: idle tabs now, busy ones after.", button("reload-pi-go", "Reload", (cx) => v.do(cx, { type: "pi_reload_all" }))),
    row("restart_all_claude", "Restart all Claude tabs", "Each resumes its conversation: idle tabs now, busy ones after.", button("restart-claude-go", "Restart", (cx) => v.do(cx, { type: "claude_restart_changed", all: true }))),
  ),
];
