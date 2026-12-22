// Appearance & Layout: the look, the columns, the window's own files, sessions and folders.

import { Kbd, Select, Text } from "deckhand-ui";
import { setUi, toast } from "deckhand";
import { stepText, titled } from "./model.js";
import { beside, button, group, pick, row } from "./parts.js";
import { setting } from "./switches.js";

const MODES = [["system", "System"], ["light", "Light"], ["dark", "Dark"]];
const SIZES = [["small", "Small"], ["medium", "Medium"], ["default", "Default"], ["large", "Large"]];
/** Where it is on a Mac, unless Deckhand was first installed before 0.1.7. */
const UI_FOLDER = "~/Library/Application Support/Deckhand/ui";
const FOLDERS = ["jobs", "memory", "atlas", "chats"];

/**
 * Opens the folder of the user's own themes, keys, layouts and panels in the Files tab. The core takes a
 * whole path only, and names a neighbour of that folder: the mods', when there is one.
 */
const openUiFolder = (v, cx) =>
  v.do(cx, { type: "atlas_overview" }, ({ paths }, cx) => {
    const mods = paths?.mods_dir ?? "";
    if (mods.endsWith("/mods")) return v.do(cx, { type: "open_workspace", path: mods.replace(/mods$/, "ui") }, () => v.leave());
    cx.write_to_clipboard(UI_FOLDER);
    toast("The folder's path is on the clipboard: open it with Open in IDE…");
  });

const askFolder = (v, cx, kind) =>
  v.ask(cx, {
    title: "Change a folder",
    description: "Each is in the main folder unless you say otherwise. What is in the old one stays there.",
    submit: "Use folder",
    fields: [
      { key: "kind", label: "Folder", kind: "choice", value: kind, options: FOLDERS.map((one) => [one, titled(one)]) },
      { key: "path", label: "Path", hint: "Absolute, or from ~/. Leave it empty for the default.", optional: true },
    ],
    run: ({ kind, path }) => ({ type: "set_folder", kind, path }),
  });

const askMainFolder = (v, cx) =>
  v.ask(cx, {
    title: "Main folder",
    description: "Jobs, memory, Atlas and chats live here. Nothing is moved from the folder before.",
    submit: "Use folder",
    fields: [
      { key: "path", label: "Path", hint: "Absolute, or from ~/. Leave it empty to have none.", value: v.item("main_folder").value ?? "", optional: true },
      { key: "create", label: "If it is not there", kind: "choice", value: "no", options: [["no", "Say so"], ["yes", "Make it"]] },
    ],
    run: ({ path, create }) => ({ type: "set_home_dir", path, create: create === "yes" }),
  });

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

export function appearance(v) {
  const { s } = v;
  const pt = s.term_text_pt ?? 0;
  const resize = (by) => (cx) => v.do(cx, { type: "set_terminal_text_size", pt: by === 0 ? 0 : stepText(pt, by) });
  const right = v.status.value?.right_open;
  const main = v.item("main_folder").value;
  return [
    group(
      "Look",
      "",
      row("look", "Theme", "The window, terminals and editor follow it.", Select.new(v.selects.look).label("Theme").w(200).on_change((name, cx) => v.do(cx, { type: "set_theme", name }))),
      row("appearance", "Appearance", "System follows macOS.", pick("appearance-mode", MODES, s.appearance ?? "system", (mode, cx) => v.do(cx, { type: "set_appearance", mode }))),
      row("text_size", "Text size", "Sidebar, tabs, menus and panels.", pick("text-size", SIZES, s.text_size ?? "default", (size, cx) => v.do(cx, { type: "set_text_size", size }))),
      row(
        "term_text",
        "Terminal and editor text",
        "9 to 28 points.",
        beside(
          button("term-text-less", "−", resize(-1), { disabled: pt === 0 }),
          Text.new(pt ? `${pt} pt` : "The theme's"),
          button("term-text-more", "+", resize(1), { disabled: pt >= 28 }),
          button("term-text-reset", "Reset", resize(0), { variant: "ghost", disabled: pt === 0 }),
        ),
      ),
      setting(v, "reduce_motion"),
      setting(v, "dim_panes"),
    ),
    group(
      "Layout",
      "",
      row("inspector", "Inspector", "The panel beside your work, with a session's details and tools.", button("inspector-toggle", right ? "Hide" : "Show", (cx) => v.do(cx, { type: "set_layout", right_open: !right }))),
      row("inspector-width", "Inspector width", "Or drag its edge.", Select.new(v.selects.width).label("Inspector width").w(120).on_change((width, cx) => v.do(cx, { type: "set_layout", right_width: Number(width) }))),
      row(
        "layout-reset",
        "Reset layout",
        "Both columns shown, at their first widths.",
        button("layout-reset-go", "Reset layout", (cx) => v.do(cx, { type: "set_layout", left_open: true, right_open: true, left_width: 300, right_width: 320, drawer_width: 420, drawer_pinned: false })),
      ),
    ),
    group(
      "Edit UI",
      "Your own themes, keys, layouts and panels are files. Save one and the window takes it over at once.",
      row("ui-folder", "Your UI folder", "Opens in the Files tab. AGENTS.md in it says what each file is for.", button("ui-folder-open", "Open UI folder", (cx) => openUiFolder(v, cx))),
      row(
        "kit-gallery",
        "Kit gallery",
        "Every component a panel can use, in the theme that is on.",
        button("kit-gallery-open", "Open Kit Gallery", () => {
          setUi({ kit_gallery: true });
          v.leave();
        }),
      ),
      row("ui-reset", "Back to the shipped layout and keys", "Works whatever is on screen, until the next save of a file of yours. Your files stay.", Kbd.new("ctrl-alt-shift-escape")),
    ),
    group(
      "Sessions",
      "",
      setting(v, "keep_sessions"),
      setting(v, "separate_core"),
      setting(v, "tidy_projects"),
      row("open-page", "Browser tab", "", button("open-page-go", "Open a page…", (cx) => askPage(v, cx))),
      row("open-app", "App tab", "An app the project on screen declares.", button("open-app-go", "Open an app…", (cx) => askApp(v, cx))),
    ),
    group(
      "Folders",
      "",
      row("main_folder", "Main folder", main || "Not set. Jobs, memory, Atlas and chats live in it.", button("main-folder-change", main ? "Change…" : "Choose…", (cx) => askMainFolder(v, cx))),
      row("subfolders", "Subfolders", "Jobs, memory, Atlas and chats: each the default or yours.", button("subfolders-change", "Change…", (cx) => askFolder(v, cx, "jobs"))),
      row("chats_dir", "Chats folder", "", beside(button("chats-default", "Use the default", (cx) => v.do(cx, { type: "set_folder", kind: "chats", path: "" }), { variant: "ghost" }), button("chats-change", "Change…", (cx) => askFolder(v, cx, "chats")))),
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
}
