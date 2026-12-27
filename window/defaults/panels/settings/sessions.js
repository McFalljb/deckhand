// Sessions & Files: what is kept, where Deckhand keeps it, the agents' own files, and what puts things right.

import { FILES, openOwn } from "./files.js";
import { HARNESSES, harnessName, lacking, titled } from "./model.js";
import { beside, button, dim, group, hero, line, note, pill, row, slim, spot, wide } from "./parts.js";
import { setting } from "./switches.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {import("../../lib/protocol.gen.js").FolderKind} FolderKind */

/** The folders in the main one: what each is for. @type {Record<Exclude<FolderKind, "main">, string>} */
const FOLDERS = { jobs: "Schedules and their runs", memory: "What agents write down for later", atlas: "Atlas's prompt", chats: "Where chats run" };

/** Where Deckhand keeps something: nothing where there is no folder for it, or none was read. @param {Settings} v @param {FolderKind} kind */
const folderOf = ({ views: { settings } }, kind) => settings?.folders.find(({ folder }) => folder === kind);

/** The core takes a whole path. */
const whole = (/** @type {{ path?: string }} */ { path }) => (path && !path.startsWith("/") ? "Path: the whole one is needed, from its first /." : "");

const reveal = (/** @type {Settings} */ v, /** @type {string} */ path) => (/** @type {Context} */ cx) => v.do(cx, { type: "file.reveal_outside", path });

/** @param {Settings} v @param {Context} cx */
const askPage = (v, cx) =>
  v.ask(cx, {
    title: "Open a browser tab",
    submit: "Open tab",
    fields: [{ key: "url", label: "Web address", hint: "Leave it empty for a blank page.", optional: true }],
    run: ({ url }) => ({ type: "browser.open", url: url || "about:blank" }),
    then: () => v.leave(),
  });

/** @param {Settings} v @param {Context} cx */
const askApp = (v, cx) =>
  v.ask(cx, {
    title: "Open an app tab",
    submit: "Open tab",
    fields: [{ key: "name", label: "App", hint: "The name the project declares it by." }],
    run: ({ name }) => ({ type: "app.open", app: { kind: "listed", name } }),
    then: () => v.leave(),
  });

/** @param {Settings} v @param {Context} cx */
const askMainFolder = (v, cx) => {
  const before = folderOf(v, "main")?.path ?? "";
  v.ask(cx, {
    title: "Main folder",
    description: "Jobs, memory, Atlas and chats live here. Nothing is moved from the folder before.",
    submit: "Use folder",
    fields: [
      { key: "path", label: "Path", hint: "Leave it empty to have none.", value: before, optional: true, folder: true },
      { key: "create", label: "If it is not there", kind: "choice", value: "no", options: [["no", "Say so"], ["yes", "Make it"]] },
    ],
    check: whole,
    run: ({ path, create }) => ({ type: "folder.set", folder: "main", ...(path && { path, ...(create === "yes" && { create: true }) }) }),
    then: (_, cx) => v.set(cx, { formerHome: before }),
  });
};

/** @param {Settings} v @param {Context} cx @param {keyof typeof FOLDERS} kind @param {string} path */
const askFolder = (v, cx, kind, path) =>
  v.ask(cx, {
    title: `${titled(kind)} folder`,
    description: `${FOLDERS[kind]}. What is in the old one stays there.`,
    submit: "Use folder",
    fields: [{ key: "path", label: "Path", value: path, folder: true }],
    check: whole,
    run: ({ path }) => ({ type: "folder.set", folder: kind, path }),
  });

/** A folder in the main one, on a line: where it is now, and whether that is the default. @param {Settings} v @param {keyof typeof FOLDERS} kind */
function folder(v, kind) {
  const { path = "", chosen = false } = folderOf(v, kind) ?? {};
  const id = `folder-${kind}`;
  const quiet = /** @type {const} */ ({ variant: "ghost" });
  const one = slim(
    id,
    titled(kind),
    path ? dim(path, true) : dim(lacking(v.views.settings, "") || "Choose a main folder first"),
    chosen && pill(["info", "Custom"]),
    path && button(`${id}-reveal`, "Reveal", reveal(v, path), quiet),
    chosen && button(`${id}-reset`, "Reset", (cx) => v.do(cx, { type: "folder.set", folder: kind }), quiet),
    button(`${id}-change`, "Change…", (cx) => askFolder(v, cx, kind, chosen ? path : ""), { ...quiet, disabled: !v.views.settings, tip: `${FOLDERS[kind]}.` }),
  );
  return kind === "chats" ? spot("chats_dir", one) : kind === "jobs" ? spot("subfolders", one) : one;
}

/** @param {Settings} v */
function folders(v) {
  const unread = !v.views.settings;
  const main = folderOf(v, "main")?.path;
  const former = v.formerHome !== main && v.formerHome;
  return group(
    "Storage",
    "What Deckhand keeps for you. Each folder is in the main one unless you say otherwise.",
    hero(
      "main_folder",
      { icon: "folder", title: "Main folder", about: main || lacking(v.views.settings, "") || "Not set. Jobs, memory, Atlas and chats live in it.", mono: Boolean(main) },
      main && button("main-folder-reveal", "Reveal", reveal(v, main), { variant: "ghost" }),
      button("main-folder-change", main ? "Change…" : "Choose…", (cx) => askMainFolder(v, cx), { variant: main ? "secondary" : "primary", disabled: unread }),
    ),
    former && row("main-folder-former", "Your previous main folder", `${former} is as it was: nothing was moved.`, button("main-folder-former-reveal", "Reveal", reveal(v, former), { variant: "ghost" })),
    /** @type {(keyof typeof FOLDERS)[]} */ (Object.keys(FOLDERS)).map((kind) => folder(v, kind)),
  );
}

/** @param {Settings} v */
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
    row("setup", "Set up Deckhand", "Coding agents, main folder, chats.", button("setup-open", "Set up…", (cx) => v.do(cx, { type: "setup.open", open: true }, () => v.leave()))),
    wide(
      note("When something looks out of date. A busy tab is left alone until it is idle."),
      line(
        spot("rescan", button("rescan-go", "Rescan sessions", (cx) => v.do(cx, { type: "project.rescan" }), { icon: "refresh-cw", tip: "Looks for projects, sessions and accounts again" })),
        spot("refresh_shell_env", button("shell-env-go", "Refresh shell environment", (cx) => v.do(cx, { type: "setup.refresh_shell_env" }), { icon: "square-terminal", tip: "Your login shell's PATH and variables, for new tabs" })),
        spot("reload_all_pi", button("reload-pi-go", "Reload pi tabs", (cx) => v.do(cx, { type: "agent.reload", which: { kind: "all", harness: "pi" } }), { icon: "pi", tip: "pi reads its settings again: idle tabs now, busy ones after" })),
        spot("restart_all_claude", button("restart-claude-go", "Restart Claude tabs", (cx) => v.do(cx, { type: "agent.restart", which: { kind: "all", harness: "claude" } }), { icon: "claude", tip: "Each resumes its conversation: idle tabs now, busy ones after" })),
      ),
    ),
  ),
];
