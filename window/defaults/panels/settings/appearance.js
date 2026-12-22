// Appearance: the look, the text, and what moves. Inspector & Layout: the columns, and the window's own files.

import { Kbd, Select, Text } from "deckhand-ui";
import * as deckhand from "deckhand";
import { setUi, toast } from "deckhand";
import { facts, plural, stepText } from "./model.js";
import { beside, button, group, pick, row, said, spot } from "./parts.js";
import { setting } from "./switches.js";

const MODES = [["system", "System"], ["light", "Light"], ["dark", "Dark"]];
const SIZES = [["small", "Small"], ["medium", "Medium"], ["default", "Default"], ["large", "Large"]];
/** Where it is on a Mac, unless Deckhand was first installed before 0.1.7. */
const UI_FOLDER = "~/Library/Application Support/Deckhand/ui";
/** The Inspector's first width, and the left column's. */
const INSPECTOR = 320;
const SIDEBAR = 280;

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

export function appearance(v) {
  const { s } = v;
  const pt = s.term_text_pt ?? 0;
  const resize = (by) => (cx) => v.do(cx, { type: "set_terminal_text_size", pt: by === 0 ? 0 : stepText(pt, by) });
  return [
    group(
      "Look",
      "The window, terminals and editor follow it.",
      row("look", "Theme", "", Select.new(v.selects.look).label("Theme").w(200).on_change((name, cx) => void v.do(cx, { type: "set_theme", name }))),
      row("appearance", "Mode", "System follows macOS.", pick("appearance-mode", MODES, s.appearance ?? "system", (mode, cx) => v.do(cx, { type: "set_appearance", mode }))),
    ),
    group(
      "Text",
      "",
      row("text_size", "Text size", "Sidebar, tabs, menus and panels.", pick("text-size", SIZES, s.text_size ?? "default", (size, cx) => v.do(cx, { type: "set_text_size", size }))),
      row(
        "term_text",
        "Terminal and editor text",
        "9 to 28 points.",
        beside(
          button("term-text-reset", "Reset", resize(0), { variant: "ghost", disabled: pt === 0 }),
          button("term-text-less", "−", resize(-1), { disabled: pt === 0 }),
          Text.new(pt ? `${pt} pt` : "The theme's"),
          button("term-text-more", "+", resize(1), { disabled: pt >= 28 }),
        ),
      ),
    ),
    group("Motion and focus", "", setting(v, "reduce_motion"), setting(v, "dim_panes")),
  ];
}

// ---- how fast the window draws ----

/** @typedef {{ count: number, last_ms: number, p50_ms: number, p95_ms: number, max_ms: number, slow_count: number }} PerfStats */
/** @typedef {{ frames: PerfStats, panels: (PerfStats & { name: string })[], commands: (PerfStats & { type: string })[] }} PerfSnapshot */

/** What the window has measured up to now, or `null` where nothing measures it. Asked for by hand, never while drawing. @returns {PerfSnapshot | null} */
export const measured = () => /** @type {any} */ (deckhand).perfSnapshot?.() ?? null;

/** A frame at 60 Hz, in ms: a panel that takes longer to draw holds one up. */
const FRAME = 16;
const SLOWEST = 5;

const slowestFirst = (all) => (all ?? []).toSorted((a, b) => b.max_ms - a.max_ms);
const times = ({ p50_ms, p95_ms, max_ms }) => Text.new(`p50 ${p50_ms.toFixed(1)} · p95 ${p95_ms.toFixed(1)} · max ${max_ms.toFixed(1)} ms`).size("sm").mono();

function telemetry(v) {
  const { perf } = v;
  if (!perf) return group("Frontend performance", "", spot("perf", said("Telemetry available in the desktop window.")));
  return group(
    "Frontend performance",
    `How long the window takes. A panel that took over ${FRAME} ms held up a frame.`,
    row("perf", "Measured when you came to this page", "", button("perf-refresh", "Refresh", (cx) => v.set(cx, { perf: measured() }))),
    row("perf-frames", "Frames", `${perf.frames.count} drawn`, times(perf.frames)),
    slowestFirst(perf.panels).map((panel, i) => row(`perf-panel-${i}`, panel.name, facts("Panel", plural(panel.count, "draw")), times(panel).ink(panel.max_ms > FRAME ? "warning" : "secondary"))),
    slowestFirst(perf.commands).slice(0, SLOWEST).map((command, i) => row(`perf-command-${i}`, command.type, facts("Core command", `${command.count} sent`), times(command))),
  );
}

export function layout(v) {
  const right = v.status.value?.right_open;
  const set = (request) => (cx) => v.do(cx, { type: "set_layout", ...request });
  return [
    group(
      "Inspector",
      "The panel beside your work, with a session's details and tools.",
      row("inspector", "Show the Inspector", "", button("inspector-toggle", right ? "Hide" : "Show", set({ right_open: !right }))),
      row("inspector-width", "Width", "Or drag its edge.", Select.new(v.selects.width).label("Inspector width").w(120).on_change((width, cx) => void v.do(cx, { type: "set_layout", right_width: Number(width) }))),
      row("inspector-reset", "Reset Inspector", "Shown, at its first width. The rest of the window stays as it is.", button("inspector-reset-go", "Reset Inspector", set({ right_open: true, right_width: INSPECTOR }))),
    ),
    group(
      "Whole window",
      "",
      row(
        "layout-reset",
        "Reset layout",
        "Both columns shown, and Atlas unpinned, all at their first widths.",
        button("layout-reset-go", "Reset layout", set({ left_open: true, right_open: true, left_width: SIDEBAR, right_width: INSPECTOR, drawer_width: 420, drawer_pinned: false })),
      ),
    ),
    group(
      "Edit the UI",
      "Your own themes, keys, layouts and panels are files. Save one and the window takes it over at once.",
      spot("edit_ui", row("ui-folder", "Your UI folder", "Opens in the Files tab. AGENTS.md in it says what each file is for.", button("ui-folder-open", "Open UI folder", (cx) => openUiFolder(v, cx)))),
      row(
        "kit-gallery",
        "Kit Gallery",
        "Every component a panel can use, in the theme that is on.",
        button("kit-gallery-open", "Open Kit Gallery", () => {
          setUi({ kit_gallery: true });
          v.leave();
        }),
      ),
      row("panel-problems", "Panel problems", "A file that is wrong changes nothing: the last good one stays, and the reason is beside it, in <name>.error.", button("panel-problems-open", "Look for .error files", (cx) => openUiFolder(v, cx), { variant: "ghost" })),
      row("ui-reset", "Back to the shipped layout and keys", "Works whatever is on screen, until the next save of a file of yours. Your files stay.", Kbd.new("ctrl-alt-shift-escape")),
    ),
    telemetry(v),
  ];
}
