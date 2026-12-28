// Appearance: the look, the text, and what moves. Inspector & Layout: the columns, and the window's own files.

import { Badge, Card, Icon, Kbd, Select, Stack, Text } from "deckhand-ui";
import { command, perfSnapshot, setUi, toast } from "deckhand";
import { editorOf } from "./editor.js";
import { LOOKS, facts, lacking, stepText, titled, valueOf } from "./model.js";
import { beside, block, button, columns, dim, group, line, note, option, pick, row, said, slim, spot, toggle } from "./parts.js";
import { setting } from "./switches.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {import("deckhand").PerfStats} PerfStats */

const MODES = [["system", "System"], ["light", "Light"], ["dark", "Dark"]];
const SIZES = [["small", "Small"], ["medium", "Medium"], ["default", "Default"], ["large", "Large"]];
/** Where it is on a Mac, for as long as the window has not said where its data is. */
const UI_FOLDER = "~/Library/Application Support/Deckhand/ui";
/** The Inspector's first width, and the left column's. */
const INSPECTOR = 320;
const SIDEBAR = 280;

/** Opens the folder of the user's own themes, keys, layouts and panels in the Files tab: it is beside `editor.json`. @param {Settings} v @param {Context} cx */
function openUiFolder(v, cx) {
  const { path } = editorOf(v) ?? {};
  if (path) return v.do(cx, { type: "workspace.open", path: path.replace(/[^/]+$/, "ui") }, () => v.leave());
  cx.write_to_clipboard(UI_FOLDER);
  toast("The folder's path is on the clipboard: open it with Open in IDE…");
}

/** What a setting is at, and why there is nothing to show of it. @template {import("../../lib/protocol.gen.js").SettingName} N @param {Settings} v @param {N} name */
function read({ views: { settings } }, name) {
  const now = valueOf(settings, name);
  return { now, lacks: lacking(settings, now) };
}

/** @param {Settings} v @param {Context} cx @param {import("../../lib/protocol.gen.js").Setting} setting */
const change = (v, cx, setting) => v.do(cx, { type: "setting.set", setting });

/** The themes as they are to choose from, the one that is on marked; it is offered too when it is the user's own. @param {Settings} v @param {string} [now] */
function themes(v, now) {
  const all = !now || LOOKS.some(([name]) => name === now) ? LOOKS : [...LOOKS, [now, titled(now), "Your own, from your UI folder."]];
  return columns(
    300,
    all.map(([name, label, about]) =>
      option(
        `${label} theme`,
        name === now,
        (cx) => change(v, cx, { name: "theme", value: name }),
        Stack.new().flex_1().min_w_0().spacing("xxs").child(Text.new(label).weight("medium")).child(note(about)),
        name === now && [Badge.new("Active").tone("accent"), Icon.new("check").ink("accent")],
      ),
    ),
  );
}

/** @param {Settings} v */
export function appearance(v) {
  const [theme, mode, size, text] = [read(v, "theme"), read(v, "appearance"), read(v, "text_size"), read(v, "terminal_text_size")];
  const look = v.views.settings?.ui_look;
  const chosen = [look?.theme, look?.layout, look?.panels.status_bar].flatMap((source) =>
    source?.kind === "plugin" ? [`${source.plugin} / ${"pane" in source ? source.pane : source.id}`] : [],
  );
  const pt = text.now ?? 0;
  const resize = (/** @type {number} */ by) => (/** @type {Context} */ cx) => change(v, cx, { name: "terminal_text_size", value: by === 0 ? 0 : stepText(pt, by) });
  return [
    block("Theme", theme.lacks || "The shipped palette for terminals and the window unless you choose another window theme.", spot("look", themes(v, theme.now))),
    group("Appearance & UI", "", row("window-look", "Theme, layout and status bar", chosen.length ? `Selected: ${chosen.join(" · ")}` : "Choose an approved local version or reset to the shipped UI. Approval alone changes nothing.", button("choose-ui", "Choose…", () => {
      const ask = /** @type {(request: { type: "choose_ui" }) => Promise<import("../../lib/store.js").Ended>} */ (/** @type {unknown} */ (command));
      void ask({ type: "choose_ui" });
    }))),
    group("", "", row("appearance", "Mode", "System follows macOS.", mode.lacks ? dim(mode.lacks) : pick("appearance-mode", MODES, mode.now, (value, cx) => change(v, cx, { name: "appearance", value })))),
    group(
      "Typography",
      "",
      row("text_size", "Interface", "Sidebar, tabs, menus and panels.", size.lacks ? dim(size.lacks) : pick("text-size", SIZES, size.now, (value, cx) => change(v, cx, { name: "text_size", value }))),
      row(
        "term_text",
        "Terminal and editor",
        "9 to 28 points.",
        beside(
          button("term-text-less", "−", resize(-1), { disabled: pt === 0 }),
          Text.new(text.lacks || (pt ? `${pt} pt` : "The theme's")).mono(),
          button("term-text-more", "+", resize(1), { disabled: text.lacks !== "" || pt >= 28 }),
          button("term-text-reset", "Reset", resize(0), { variant: "ghost", disabled: pt === 0 }),
        ),
      ),
    ),
    group("Comfort", "", setting(v, "reduce_motion"), setting(v, "dim_panes")),
  ];
}

// ---- how fast the window draws ----

/** What the window has measured up to now, or `null` where nothing measures it. Asked for by hand, never while drawing. @returns {import("deckhand").PerfSnapshot | null} */
export const measured = () => perfSnapshot() ?? null;

/** A frame at 60 Hz, in ms: a panel that takes longer to draw holds one up. */
const FRAME = 16;
const SLOWEST = 5;

/** @template {PerfStats} T @param {T[]} all */
const slowest = (all) => (all ?? []).toSorted((a, b) => b.max_ms - a.max_ms).slice(0, SLOWEST);
const inkOf = (ms) => (ms > FRAME ? "warning" : "primary");

/** A number, large, under what it is. */
const metric = (label, value, ink = /** @type {"primary" | "warning"} */ ("primary")) => Card.new().spacing("xxs").child(dim(label)).child(Text.new(value).size("xl").weight("semibold").ink(ink));

/** What took longest at most, and how long it takes as a rule. @param {string} id @param {string} name @param {PerfStats} stats */
const timed = (id, name, { p95_ms, max_ms }) => slim(id, name, null, dim(`p95 ${p95_ms.toFixed(1)}`, true), Text.new(`${max_ms.toFixed(1)} ms`).size("sm").mono().ink(inkOf(max_ms)).flex_none());

/** @param {Settings} v */
function telemetry(v) {
  const { frames, panels, commands } = v.perf ?? {};
  if (!frames) return group("Frontend performance", "", spot("perf", said("Telemetry available in the desktop window.")));
  return block(
    "Frontend performance",
    `As it was when you came to this page. A panel that takes over ${FRAME} ms holds up a frame.`,
    spot("perf", columns(150, metric("Frame, usual", `${frames.p50_ms.toFixed(1)} ms`), metric("Frame, p95", `${frames.p95_ms.toFixed(1)} ms`, inkOf(frames.p95_ms)), metric("Frame, longest", `${frames.max_ms.toFixed(1)} ms`, inkOf(frames.max_ms)), metric("Frames drawn", String(frames.count)))),
    columns(
      300,
      panels?.length > 0 && group("Slowest panels", "", slowest(panels).map((panel, i) => timed(`perf-panel-${i}`, panel.name, panel))),
      commands?.length > 0 && group("Slowest core commands", "", slowest(commands).map((command, i) => timed(`perf-command-${i}`, command.type, command))),
    ),
    line(button("perf-refresh", "Refresh", (cx) => v.set(cx, { perf: measured() }), { icon: "refresh-cw" })),
  );
}

/** @param {Settings} v */
export function layout(v) {
  const { navigation } = v.views;
  const right = navigation?.right_open;
  const width = lacking(navigation, navigation?.right_width);
  const set = (/** @type {import("../../lib/protocol.gen.js").ViewLayout} */ request) => (/** @type {Context} */ cx) => v.do(cx, { type: "view.layout", ...request });
  return [
    group(
      "Workspace columns",
      "",
      row("inspector", "Inspector", facts(lacking(navigation, right), "A session's details and tools, beside your work."), toggle("inspector-toggle", right, (right_open, cx) => set({ right_open })(cx))),
      row("inspector-width", "Inspector width", "Or drag its edge.", width ? dim(width) : Select.new(v.selects.width).label("Inspector width").w(120).on_change((width, cx) => void set({ right_width: Number(width) })(cx))),
      row("inspector-reset", "Reset the Inspector", `Shown, ${INSPECTOR} px wide. The rest of the window stays as it is.`, button("inspector-reset-go", "Reset Inspector", set({ right_open: true, right_width: INSPECTOR }))),
      row(
        "layout-reset",
        "Reset the layout",
        `The sidebar at ${SIDEBAR} px and the Inspector at ${INSPECTOR} px, both shown, and Atlas unpinned.`,
        button("layout-reset-go", "Reset layout", set({ left_open: true, right_open: true, left_width: SIDEBAR, right_width: INSPECTOR, drawer_width: 420, drawer_pinned: false })),
      ),
    ),
    group(
      "Customize Deckhand",
      "",
      spot("edit_ui", row("ui-folder", "Your UI folder", "Your own themes, keys, layouts and panels. Save a file and the window takes it over at once.", button("ui-folder-open", "Open UI folder", (cx) => openUiFolder(v, cx), { icon: "folder-open" }))),
      row("panel-problems", "When a file is wrong", "Nothing changes: the last good one stays, and the reason is beside it, in <name>.error.", button("panel-problems-open", "Look for .error files", (cx) => openUiFolder(v, cx), { variant: "ghost" })),
      row(
        "kit-gallery",
        "Kit Gallery",
        "Every component a panel can use, in the theme that is on.",
        button("kit-gallery-open", "Open Kit Gallery", () => {
          setUi({ kit_gallery: true });
          v.leave();
        }),
      ),
      row("ui-reset", "Emergency reset", "Back to the shipped layout and keys, until the next save of a file of yours. Your files stay.", Kbd.new("ctrl-alt-shift-escape")),
    ),
    telemetry(v),
  ];
}
