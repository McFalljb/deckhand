// The files Settings opens in an editor tab. The window's own actions for them (`edit_pi_settings` and such) do
// nothing there (`window/src/host.rs`), so each is opened by its path.

import { toast } from "deckhand";

/** The folder Claude Code reads for the account your shell uses, as the core has it. */
const claudeFolder = (v) => (v.core?.claude_accounts ?? []).find((account) => account.default)?.dir ?? "~/.claude";

/** The agents' own files for every project. `pi` and Claude Code read them from there unless a variable says otherwise. */
export const FILES = [
  { id: "file-pi-settings", harness: "pi", name: "settings.json", hint: "Its settings.", path: () => "~/.pi/agent/settings.json" },
  { id: "file-pi-models", harness: "pi", name: "models.json", hint: "Its providers and models.", path: () => "~/.pi/agent/models.json" },
  { id: "file-pi-agents", harness: "pi", name: "AGENTS.md", hint: "What it reads itself in every project.", path: () => "~/.pi/agent/AGENTS.md" },
  { id: "file-claude-settings", harness: "claude", name: "settings.json", hint: "Its settings, permissions and hooks.", path: (v) => `${claudeFolder(v)}/settings.json` },
  { id: "file-claude-md", harness: "claude", name: "CLAUDE.md", hint: "What it reads itself in every project.", path: (v) => `${claudeFolder(v)}/CLAUDE.md` },
];

const name = (path) => path.split("/").pop();

/**
 * Opens a file and leaves Settings for it. With no session on screen it opens in Atlas's. One that is not there
 * is made if the user says so, but only where the core lets a file be made from here: in a project (`make`).
 */
export function openFile(v, cx, path, make = false) {
  const behind = !v.session.value;
  v.do(
    cx,
    { type: "open_file", path, ...(behind && { background: true }) },
    ({ refused }) => {
      if (refused) return toast(refused, "danger");
      v.leave();
      if (behind) toast(`${name(path)} is open in Atlas's tabs`);
    },
    (error, cx) => {
      if (error !== "no such file") return false;
      if (!make) return toast(`There is no ${path} yet. Its agent makes it, or you can in a shell.`, "warning"), true;
      v.ask(cx, {
        title: `Create ${name(path)}?`,
        description: `There is no ${path} yet. An empty one is made and opened.`,
        submit: "Create file",
        fields: [],
        run: () => ({ type: "create_file", path }),
        then: ({ path: made }, cx) => openFile(v, cx, made ?? path, make),
      });
      return true;
    },
  );
}

/** Atlas's prompt: in its folder, or while there is no main folder beside the mods, in Deckhand's own. */
export const openAtlasPrompt = (v, cx) =>
  v.do(cx, { type: "get_state" }, ({ settings }, cx) => {
    const folder = settings?.folders?.atlas?.path;
    if (folder) return openFile(v, cx, `${folder}/ATLAS.md`);
    v.do(cx, { type: "atlas_overview" }, ({ paths }, cx) => {
      const mods = paths?.mods_dir ?? "";
      if (mods.endsWith("/mods")) openFile(v, cx, mods.replace(/mods$/, "atlas/ATLAS.md"));
      else toast("Set the main folder first: ATLAS.md is kept in it", "warning");
    });
  });
