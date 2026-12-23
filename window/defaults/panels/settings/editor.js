// Editor: how files are saved and shown, in every editor of the window. The window keeps this itself, in
// `editor.json` (`window/src/editor_file.rs`), and says what it is as `ui.editor`: the core knows none of it.
// Another part of that file has a group of its own here.

import { command, toast } from "deckhand";
import { openFile } from "./files.js";
import { button, group, line, pick, row, said, toggle, wide } from "./parts.js";

const AUTOSAVE = [["off", "Off"], ["pause", "After a pause"], ["leave", "On leaving the file"]];
const CAREFUL = "It stops for a file that changed on disk, and leaves out files that may hold a secret.";
const WHEN = {
  off: "Files are saved when you press ⌘S.",
  pause: `A second after you stop typing. ${CAREFUL}`,
  leave: `When you go to another tab, panel or app. ${CAREFUL}`,
};
const WIDTHS = [2, 4, 8];

/** Changes some settings. The window takes it from the press alone: it is sent before anything is waited for. */
function change(settings) {
  const refused = (why) => toast(why || "The setting was not saved", "danger");
  command(/** @type {any} */ ({ type: "set_editor", ...settings })).then(({ ok, error }) => ok || refused(error), (why) => refused(why?.message));
}

export function editor(v) {
  const now = v.editor.value ?? {};
  const { path, problem } = now;
  const onOff = (id, label, hint) => row(id, label, hint, toggle(`${id}-toggle`, now[id], (on) => change({ [id]: on })));
  const widths = WIDTHS.includes(now.tab_size) || !now.tab_size ? WIDTHS : [...WIDTHS, now.tab_size];
  return [
    problem && group("", "", said(problem, "danger"), path && wide(line(button("editor-file", "Open editor.json", (cx) => openFile(v, cx, path), { icon: "file" })))),
    group(
      "Saving",
      "",
      row("autosave", "Autosave", WHEN[now.autosave] ?? "", pick("autosave-when", AUTOSAVE, now.autosave, (autosave) => change({ autosave }))),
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
      row("hard_tabs", "Indent with", "", pick("hard_tabs-with", [[false, "Spaces"], [true, "Tabs"]], now.hard_tabs, (hard_tabs) => change({ hard_tabs }))),
      row("tab_size", "Tab size", "", pick("tab_size-width", widths.map((width) => [width, String(width)]), now.tab_size, (tab_size) => change({ tab_size }))),
    ),
  ];
}
