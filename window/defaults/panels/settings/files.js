// The files Settings opens in an editor tab. The ones for every project are the window's own actions
// (`UserFiles` in `window/src/host.rs`): it knows where PI_CODING_AGENT_DIR, CLAUDE_CONFIG_DIR and Atlas's folder
// put them. A project's are opened by their paths.

import { run, toast } from "deckhand";

/** @typedef {import("./main.js").default} Settings */

/** The agents' own files for every project, and the action that opens each. */
export const FILES = [
  { id: "file-pi-settings", harness: "pi", name: "settings.json", hint: "Its settings.", action: /** @type {const} */ ("edit_pi_settings") },
  { id: "file-pi-models", harness: "pi", name: "models.json", hint: "Its providers and models.", action: /** @type {const} */ ("edit_pi_models") },
  { id: "file-pi-agents", harness: "pi", name: "AGENTS.md", hint: "What it reads itself in every project.", action: /** @type {const} */ ("edit_pi_agents_md") },
  { id: "file-claude-settings", harness: "claude", name: "settings.json", hint: "Its settings, permissions and hooks.", action: /** @type {const} */ ("edit_claude_settings") },
  { id: "file-claude-md", harness: "claude", name: "CLAUDE.md", hint: "What it reads itself in every project.", action: /** @type {const} */ ("edit_claude_md") },
];

const name = (/** @type {string} */ path) => path.split("/").pop();

/**
 * Opens a file and leaves Settings for it. With no session on screen it opens in Atlas's. One that is not there
 * is made if the user says so, but only where the core lets a file be made from here: in a project (`make`).
 * @param {Settings} v
 * @param {import("gpui-kit").Context} cx
 * @param {string} path
 */
export function openFile(v, cx, path, make = false) {
  const behind = !v.session.value;
  v.do(
    cx,
    { type: "file.open", path, ...(behind && { background: true }) },
    () => {
      v.leave();
      if (behind) toast(`${name(path)} is open in Atlas's tabs`);
    },
    (ended, cx) => {
      if (ended.end !== "refused" || ended.refusal.code !== "not_found") return false;
      if (!make) return toast(`There is no ${path} yet. Its agent makes it, or you can in a shell.`, "warning"), true;
      v.ask(cx, {
        title: `Create ${name(path)}?`,
        description: `There is no ${path} yet. An empty one is made and opened.`,
        submit: "Create file",
        fields: [],
        run: () => ({ type: "file.create", path }),
        then: (/** @type {Partial<import("../../lib/protocol.gen.js").PathReply>} */ made, cx) => openFile(v, cx, made.path ?? path, make),
      });
      return true;
    },
  );
}

/**
 * Opens a file that is for every project, and leaves Settings for it. The window does it once this is done.
 * @param {Settings} v
 * @param {import("deckhand").ActionId} action
 */
export function openOwn(v, action) {
  v.leave();
  run(action);
}
