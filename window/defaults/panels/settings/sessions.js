// Sessions & Files: what is kept, where Deckhand keeps it, the agents' own files, and what puts things right.

import { FILES, openOwn } from "./files.js";
import { HARNESSES, harnessName, titled } from "./model.js";
import { beside, button, dim, group, hero, line, note, pill, row, said, slim, spot, wide } from "./parts.js";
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

/** A folder in the main one, on a line: where it is now, and whether that is the default. */
function folder(v, kind) {
  const { path = "", custom = false } = v.core?.settings?.folders?.[kind] ?? {};
  const id = `folder-${kind}`;
  const quiet = /** @type {const} */ ({ variant: "ghost" });
  const one = slim(
    id,
    titled(kind),
    path ? dim(path, true) : dim(v.core?.settings ? "Choose a main folder first" : FOLDERS[kind]),
    custom && pill(["info", "Custom"]),
    path && button(`${id}-reveal`, "Reveal", (cx) => v.do(cx, { type: "reveal_in_finder", path }), quiet),
    custom && button(`${id}-reset`, "Reset", (cx) => v.do(cx, { type: "set_folder", kind, path: "" }), quiet),
    button(`${id}-change`, "Change…", (cx) => askFolder(v, cx, kind, custom ? path : ""), { ...quiet, tip: `${FOLDERS[kind]}.` }),
  );
  return kind === "chats" ? spot("chats_dir", one) : kind === "jobs" ? spot("subfolders", one) : one;
}

function folders(v) {
  const main = v.item("main_folder").value;
  const former = v.formerHome !== main && v.formerHome;
  return group(
    "Storage",
    "What Deckhand keeps for you. Each folder is in the main one unless you say otherwise.",
    hero(
      "main_folder",
      { icon: "folder", title: "Main folder", about: main || "Not set. Jobs, memory, Atlas and chats live in it.", mono: Boolean(main) },
      main && button("main-folder-reveal", "Reveal", (cx) => v.do(cx, { type: "reveal_in_finder", path: main }), { variant: "ghost" }),
      button("main-folder-change", main ? "Change…" : "Choose…", (cx) => askMainFolder(v, cx), { variant: main ? "secondary" : "primary" }),
    ),
    former && row("main-folder-former", "Your previous main folder", `${former} is as it was: nothing was moved.`, button("main-folder-former-reveal", "Reveal", (cx) => v.do(cx, { type: "reveal_in_finder", path: former }), { variant: "ghost" })),
    v.core?.error && said(v.core.error, "danger"),
    Object.keys(FOLDERS).map((kind) => folder(v, kind)),
  );
}

export const sessions = (v) => [
  folders(v),
  group(
    "Global agent config files",
    "What the agents read in every project. Each opens in an editor tab.",
    wide(line(FILES.map((file) => spot(file.id, button(`${file.id}-open`, `${file.harness === "claude" ? "Claude" : harnessName(file.harness)} ${file.name}`, () => openOwn(v, file.action), { icon: HARNESSES[file.harness].icon, tip: file.hint }))))),
  ),
  group(
    "Sessions",
    "",
    setting(v, "keep_sessions"),
    setting(v, "tidy_projects"),
    row("open-page", "Open in a tab", "A web page, or an app the project on screen declares.", beside(button("open-page-go", "Web page…", (cx) => askPage(v, cx)), button("open-app-go", "App…", (cx) => askApp(v, cx)))),
  ),
  group(
    "Set up and repair",
    "",
    row("setup", "Setup checklist", "Coding agents, main folder, chats.", button("setup-open", "Set up…", (cx) => v.do(cx, { type: "setup_sheet", open: true }, () => v.leave()))),
    wide(
      note("When something looks out of date. A busy tab is left alone until it is idle."),
      line(
        spot("rescan", button("rescan-go", "Rescan sessions", (cx) => v.do(cx, { type: "rescan" }), { icon: "refresh-cw", tip: "Looks for projects, sessions and accounts again" })),
        spot("refresh_shell_env", button("shell-env-go", "Refresh shell environment", (cx) => v.do(cx, { type: "refresh_shell_env" }), { icon: "square-terminal", tip: "Your login shell's PATH and variables, for new tabs" })),
        spot("reload_all_pi", button("reload-pi-go", "Reload pi tabs", (cx) => v.do(cx, { type: "pi_reload_all" }), { icon: "pi", tip: "pi reads its settings again: idle tabs now, busy ones after" })),
        spot("restart_all_claude", button("restart-claude-go", "Restart Claude tabs", (cx) => v.do(cx, { type: "claude_restart_changed", all: true }), { icon: "claude", tip: "Each resumes its conversation: idle tabs now, busy ones after" })),
      ),
    ),
  ),
];
