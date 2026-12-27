// Editor: how files are saved and shown, in every editor of the window. The window keeps this itself, in
// `editor.json` (`window/src/editor_file.rs`), and says what it is as `ui.editor`: the core knows none of it.
// Another part of that file has a group of its own here.

import { command, toast } from "deckhand";
import { openFile } from "./files.js";
import { lacking, went, whyNot } from "./model.js";
import { button, dim, group, line, pick, row, said, toggle, wide } from "./parts.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {{ autosave: "off" | "pause" | "leave", trim_spaces: boolean, final_newline: boolean, wrap_code: boolean, wrap_markdown: boolean, line_numbers: boolean, indent_guides: boolean, hard_tabs: boolean, tab_size: number }} Editor */

/** How the editors are, the file that says so, and what is wrong with it: nothing before the window said it. @param {Settings} v */
export const editorOf = (v) => /** @type {(Editor & { path?: string, problem?: string }) | undefined} */ (v.editor.value);

const AUTOSAVE = [["off", "Off"], ["pause", "After a pause"], ["leave", "On leaving the file"]];
const CAREFUL = "It stops for a file that changed on disk, and leaves out files that may hold a secret.";
const WHEN = {
  off: "Files are saved when you press ⌘S.",
  pause: `A second after you stop typing. ${CAREFUL}`,
  leave: `When you go to another tab, panel or app. ${CAREFUL}`,
};
const WIDTHS = [2, 4, 8];

/** Changes some settings. The window takes it from the press alone: it is sent before anything is waited for. @param {Partial<Editor>} settings */
function change(settings) {
  // A window command (not a core command), with the same end as one.
  const save = /** @type {(request: Partial<Editor> & { type: "set_editor" }) => Promise<import("../../lib/store.js").Ended>} */ (/** @type {unknown} */ (command));
  void save({ type: "set_editor", ...settings }).then((ended) => {
    if (!went(ended)) toast(whyNot(ended) || "The setting was not saved", ended.end === "unknown" ? "warning" : "danger");
  });
}

/** @param {Settings} v */
export function editor(v) {
  const now = editorOf(v);
  const lacks = lacking(now, now);
  const { path, problem, tab_size } = now ?? {};
  const choose = (/** @type {Parameters<typeof pick>} */ ...given) => (lacks ? dim(lacks) : pick(...given));
  const onOff = (/** @type {keyof Editor} */ id, /** @type {string} */ label, /** @type {string} */ hint) => row(id, label, hint, toggle(`${id}-toggle`, now?.[id], (on) => change({ [id]: on })));
  const widths = WIDTHS.includes(tab_size) || !tab_size ? WIDTHS : [...WIDTHS, tab_size];
  return [
    problem && group("", "", said(problem, "danger"), path && wide(line(button("editor-file", "Open editor.json", (cx) => openFile(v, cx, path), { icon: "file" })))),
    group(
      "Saving",
      "",
      row("autosave", "Autosave", WHEN[now?.autosave] ?? "", choose("autosave-when", AUTOSAVE, now?.autosave, (autosave) => change({ autosave }))),
      onOff("trim_spaces", "Trim spaces at line ends", "When you save, but not on autosave. Not in Markdown, where two of them break the line."),
      onOff("final_newline", "End the file with a new line", "When you save, but not on autosave."),
    ),
    group(
      "Lines",
      "",
      onOff("wrap_code", "Wrap long lines in code", ""),
      onOff("wrap_markdown", "Wrap long lines in Markdown", ""),
      onOff("line_numbers", "Line numbers", ""),
      onOff("indent_guides", "Indent guides", ""),
    ),
    group(
      "Indent",
      "For files that do not show their own. A project's .editorconfig comes first, here and when you save.",
      row("hard_tabs", "Indent with", "", choose("hard_tabs-with", [[false, "Spaces"], [true, "Tabs"]], now?.hard_tabs, (hard_tabs) => change({ hard_tabs }))),
      row("tab_size", "Tab size", "", choose("tab_size-width", widths.map((width) => [width, String(width)]), tab_size, (tab_size) => change({ tab_size }))),
    ),
  ];
}
