// The kit gallery against a `deckhand-ui` that writes down what it is told: it draws every component
// the types declare, its search finds them, and it only ever previews. The real runtime loads it in
// `cargo test -p deckhand-shell` and `deckhand check`.

import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, load } from "./load";

const ROOT = new URL("..", import.meta.url).pathname;
const PANEL = `${ROOT}panels/kit_gallery`;
const SOURCE = readFileSync(`${PANEL}/main.js`, "utf8");
const DECLARED = readFileSync(`${ROOT}types/deckhand-ui.d.ts`, "utf8");
const COMPONENTS = [...DECLARED.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
const STATES = [...DECLARED.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);

type Call = { name: string; args: any[] };
type Drawn = { component: string; args: any[]; calls: Call[] };

const told: { what: string; args: any[] }[] = [];
const tell = (what: string) => (...args: any[]) => void told.push({ what, args });

/** An element: every method is written down and gives it back; `when` runs its branch, as the real one. */
function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const self: any = new Proxy({}, {
    get: (_, name) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        drawn.calls.push({ name: String(name), args: given });
        if (name === "when" && given[0]) given[1](self);
        return self;
      },
  });
  return self;
}

/** A state: a value, what listens to it, and whether it is open and dirty. */
function state(kind: string, args: any[]) {
  const initial = { InputState: args[1], TextAreaState: args[1], CodeEditorState: args[2], SelectState: args[2], InlineEditState: args[1] }[kind] ?? "";
  const heard: ((event: any, cx: any) => void)[] = [];
  const self = {
    kind, args, shown: false, dirty: false, rows: [] as any[], items: [] as any[], current: initial,
    value: () => self.current,
    set_value(value: string) {
      self.current = value;
      for (const handler of heard) handler({}, cx);
    },
    on: (_: string, handler: (event: any, cx: any) => void) => heard.push(handler) > 0,
    set_rows: (rows: any[]) => void (self.rows = rows),
    set_buttons: () => {},
    set_items: (items: any[]) => void (self.items = items),
    open: () => void (self.shown = true),
    is_open: () => self.shown,
    set_dirty: (dirty: boolean) => void (self.dirty = dirty),
    commit: () => !(self.shown = false),
    edit: tell("edit"),
    focus: () => {},
  };
  return self;
}

let notified = 0;
const cx = { notify: () => void notified++ };
const settings: Record<string, string> = {};

const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
const [{ default: KitGallery, FAMILIES, ICONS, SECTIONS, SESSIONS, duration, titled, tokens, visibleSections }] = await load(
  {
    "gpui-kit": { View: class {}, div: () => element("div", []) },
    "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) },
    deckhand: { setUi: tell("setUi"), toast: tell("toast"), command: tell("command"), run: tell("run"), watch: (select: any) => ({ get value() { return select({ settings }); } }) },
  },
  "panels/kit_gallery/main.js",
);


/** The states these elements were given, each as often as it was. */
const mounted = (drawn: Drawn[]) => drawn.flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind));

let gallery: any;
const draw = () => all(gallery.render(cx));
const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
const last = (one: Drawn, method: string) => one.calls.findLast((call) => call.name === method)?.args[0];
const press = (id: string) => last([...named("Button", id), ...named("IconButton", id)][0], "on_click")({}, cx);

beforeEach(() => {
  told.length = 0;
  notified = 0;
  for (const name of Object.keys(settings)) delete settings[name];
  gallery = new KitGallery();
  gallery.init(undefined, cx);
});

describe("the panel's files", () => {
  test("the manifest names the gallery's slot, which the layout has", () => {
    expect(JSON.parse(readFileSync(`${PANEL}/panel.json`, "utf8"))).toEqual({ slot: "kit_gallery", order: 0 });
    const layout = JSON.parse(readFileSync(`${ROOT}layouts/main.json`, "utf8"));
    expect(layout.layers).toContainEqual({ slot: "kit_gallery", when: "ui.kit_gallery" });
  });

  test("the script keeps to the kit, with no exception", () => {
    expect(lint(SOURCE, "main.js")).toEqual([]);
    expect(SOURCE).not.toContain("kit-lint-allow");
    expect([...SOURCE.matchAll(/from "([^"]+)"/g)].map(([, module]) => module).sort()).toEqual(["deckhand", "deckhand-ui", "gpui-kit"]);
  });
});

describe("what it draws", () => {
  test("every component the kit has, with the shells one tab at a time", () => {
    expect(COMPONENTS.length).toBeGreaterThan(30);
    const seen = new Set<string>();
    const tabs = named("Tabs", "shells")[0];
    for (const index of tabs.args[1].keys()) {
      last(named("Tabs", "shells")[0], "on_select")(index, cx);
      expect(last(named("Tabs", "shells")[0], "index")).toBe(index);
      for (const one of draw()) seen.add(one.component);
    }
    expect(COMPONENTS.filter((name) => !seen.has(name))).toEqual([]);
    expect(told).toEqual([]); // drawing does nothing but draw
  });

  test("every tone, ink, variant and size there is", () => {
    const names = (method: string) => new Set([...DECLARED.matchAll(new RegExp(`^    ${method}\\(\\w+: ("[^)]*)\\)`, "gm"))].flatMap(([, union]) => union.match(/\w+/g)!));
    const used = (component: string, method: string) => new Set(named(component).flatMap((one) => one.calls.filter((call) => call.name === method).map((call) => call.args[0])));
    expect([...names("ink")].filter((ink) => !used("Text", "ink").has(ink))).toEqual([]);
    expect([...names("variant")].filter((variant) => !used("Button", "variant").has(variant))).toEqual([]);
    expect([...names("tone")].filter((tone) => !used("Badge", "tone").has(tone))).toEqual([]);
    expect([...names("tone")].filter((tone) => named("StatusPill", tone).length === 0)).toEqual([]);
    expect(["xs", "sm", "md", "lg", "xl"].filter((size) => !used("Text", "size").has(size))).toEqual([]);
    expect([...used("BrandMark", "size")]).toEqual(["sm", "md", "lg", "xl"]);
  });

  test("Deckhand's own icons, all of them", () => {
    const files = readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""));
    expect([...ICONS].sort()).toEqual(files.sort());
    expect(ICONS.filter((icon: string) => named("Icon", icon).length === 0)).toEqual([]);
  });

  test("ids are said once, so no two controls share a state", () => {
    const ids = draw().filter((one) => ["Button", "IconButton", "Switch", "Checkbox", "Tabs", "SegmentedControl", "SettingRow", "ScrollArea"].includes(one.component)).map((one) => one.args[0]);
    expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
  });

  test("a state is one control's: none is mounted twice, whichever shell is shown", () => {
    const seen = new Set<string>();
    for (const index of named("Tabs", "shells")[0].args[1].keys()) {
      last(named("Tabs", "shells")[0], "on_select")(index, cx);
      const states = mounted(draw());
      expect(states.filter((one, i) => states.indexOf(one) !== i).map(({ kind, args }) => [kind, ...args])).toEqual([]);
      for (const { kind } of states) seen.add(kind);
    }
    expect([...seen].sort()).toEqual([...STATES].sort());
  });

  test("the states a control can be in", () => {
    const on = (component: string, method: string) => named(component).filter((one) => one.calls.some((call) => call.name === method && (call.args[0] ?? true) === true));
    for (const component of ["Button", "IconButton"]) for (const method of ["disabled", "loading", "selected"]) expect([component, method, on(component, method).length > 0]).toEqual([component, method, true]);
    for (const component of ["Input", "TextArea", "CodeEditor", "Select", "Switch", "Checkbox", "Row"]) expect([component, on(component, "disabled").length > 0]).toEqual([component, true]);
    // a row that nothing can press is drawn without its disabled look
    expect(on("Row", "disabled").every((row) => last(row, "on_click"))).toBe(true);
  });

  test("the theme that is on, and the defaults before the core says", () => {
    const pills = () => named("StatusPill").slice(0, 2).map((one) => one.args[1]);
    expect(pills()).toEqual(["Deckhand", "System"]);
    Object.assign(settings, { theme: "warm", appearance: "light" });
    expect(pills()).toEqual(["Warm", "Light"]);
  });

  test("the table sorts durations and tokens as numbers", () => {
    const rows = gallery.sessions.rows;
    expect(rows).toHaveLength(SESSIONS.length);
    expect(rows[0].cells.slice(3)).toEqual([{ text: "42m 18s", sort: 2538 }, { text: "184.2k", sort: 184200 }]);
    expect(new Set(rows.map((row: any) => row.id)).size).toBe(rows.length);
    expect(gallery.sessions.args[2]).toEqual(["Duration", "Tokens"]);
  });
});

describe("the search", () => {
  const ids = (sections: any[]) => sections.flatMap((section) => section.specimens.map(([id]: string[]) => id));

  test("finds a specimen for every component by its name", () => {
    expect(COMPONENTS.filter((name) => ids(visibleSections(name)).length === 0)).toEqual([]);
  });

  test("without words is everything, in order; more words never find more", () => {
    const every = ids(SECTIONS);
    expect(new Set(every).size).toBe(every.length);
    for (const blank of ["", "  "]) expect(ids(visibleSections(blank))).toEqual(every);
    for (const word of ["button", "SWITCH", "theme"]) {
      const found = ids(visibleSections(word));
      expect(found.length).toBeGreaterThan(0);
      expect(every.filter((id) => found.includes(id))).toEqual(found);
      expect(ids(visibleSections(`${word} disabled`)).filter((id) => !found.includes(id))).toEqual([]);
    }
    expect(visibleSections("no such thing")).toEqual([]);
  });

  test("by a section's title keeps the whole section", () => {
    for (const section of SECTIONS) expect(visibleSections(section.title)).toContainEqual(section);
  });

  test("stays within the family, and the families are all of it", () => {
    const [everything, ...families] = FAMILIES;
    expect(ids(visibleSections("", everything))).toEqual(ids(SECTIONS));
    expect(families.flatMap((family: string) => ids(visibleSections("", family)))).toEqual(ids(SECTIONS));
    expect(visibleSections("datatable", "Controls")).toEqual([]);
  });

  test("draws only what it found, and the way back from nothing", () => {
    gallery.search.set_value("datatable");
    expect(notified).toBe(1);
    expect(named("DataTable")).toHaveLength(1);
    expect(named("TextArea", gallery.notes)).toHaveLength(0);
    gallery.search.set_value("no such thing");
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["Nothing matches “no such thing”"]);
    press("clear-search");
    expect(gallery.search.value()).toBe("");
    expect(named("Section").length).toBeGreaterThanOrEqual(SECTIONS.length);
  });

  test("keeps the shell that is left when it hides the chosen one", () => {
    gallery.search.set_value("listdetailshell");
    expect(named("Tabs", "shells")[0].args[1]).toEqual(["List and detail"]);
    expect(named("ListDetailShell")).toHaveLength(1);
  });
});

describe("the overlays", () => {
  test("each opens from the header and beside the controls", () => {
    for (const [name, overlay] of [["modal", "modal"], ["sheet", "sheet"], ["confirm", "confirm"], ["palette", "palette"]]) {
      for (const from of ["open", "dialog"]) {
        gallery[overlay].shown = false;
        press(`${from}-${name}`);
        expect(gallery[overlay].shown).toBe(true);
      }
    }
  });

  test("Edit previews the selected job, then New starts a fresh create form", () => {
    gallery.search.set_value("listdetailshell");
    last(named("Row").find((one) => last(one, "label") === "Weekly digest")!, "on_click")({}, cx);
    press("job-edit");
    const form = () => named("FormModal", gallery.modal)[0];
    expect([form().args[1], last(form(), "submit_label")]).toEqual(["Edit job", "Save changes"]);
    expect([gallery.jobName.value(), gallery.jobSchedule.value(), gallery.modal.dirty]).toEqual(["Weekly digest", "weekly", false]);
    gallery.jobName.set_value("Other");
    expect(gallery.modal.dirty).toBe(true);
    last(form(), "on_close")(false, cx);
    press("jobs-new");
    expect([form().args[1], gallery.jobName.value(), gallery.modal.dirty]).toEqual(["Create job", "Nightly audit", false]);
    expect(named("ConfirmModal")[0].args[2]).toContain("past runs stay");
  });

  test("a changed form is dirty until it is as it was, and is reset when it closes", () => {
    gallery.jobName.set_value("Other");
    expect(gallery.modal.dirty).toBe(true);
    gallery.jobName.set_value("Nightly audit");
    expect(gallery.modal.dirty).toBe(false);
    gallery.jobPrompt.set_value("");
    gallery.jobSchedule.set_value("weekly");
    last(named("FormModal")[0], "on_close")(false, cx);
    expect([gallery.jobPrompt.value(), gallery.jobSchedule.value(), gallery.modal.dirty]).toEqual([gallery.notes.value(), "daily", false]);

    last(named("Switch", "sheet-restore-switch")[0], "on_change")(false, cx);
    expect(gallery.sheet.dirty).toBe(true);
    last(named("FormSheet")[0], "on_close")(false, cx);
    expect(gallery.sheetRestore).toBe(true);
  });

  test("a job without a name cannot be created, and says why", () => {
    const disabled = () => last(named("FormModal")[0], "submit_disabled");
    expect(disabled()).toBe(false);
    gallery.jobName.set_value("  ");
    expect(disabled()).toBe(true);
    expect(named("Text", "A job needs a name.")).toHaveLength(1);
  });

  test("the palette has sections, shortcuts and a disabled item", () => {
    const items = gallery.palette.items;
    expect(new Set(items.map((item: any) => item.section)).size).toBeGreaterThan(1);
    expect(items.some((item: any) => item.shortcut) && items.some((item: any) => item.disabled)).toBe(true);
  });
});

test("it only previews: whatever is pressed sends no command and runs no action", () => {
  for (let index = 0; index < 3; index++) {
    last(named("Tabs", "shells")[0], "on_select")(index, cx);
    for (const one of draw()) {
      for (const { name, args } of one.calls) {
        if (!/^on_/.test(name)) continue;
        const given = { on_size_change: [{ width: 640 }, cx], on_click: [{}, cx], on_submit: [cx], on_confirm: [cx], on_close: one.component === "InspectorPanel" ? [cx] : [false, cx], on_change: [true, cx], on_select: [0, cx], on_crumb: [0, cx], on_save: ["x", cx], on_open: ["x", cx], on_run: ["settings", cx], on_key: ["down", "", cx], on_menu: [10, 10, cx], on_drop: [["/a"], false, cx] }[name];
        // a page of the settings is chosen by its id
        args[0](...(one.component === "SettingsShell" ? ["sessions", cx] : given!));
      }
    }
    gallery.family = FAMILIES[0];
  }
  expect(new Set(told.map(({ what }) => what))).toEqual(new Set(["setUi", "toast", "edit"]));
  expect(told.filter(({ what }) => what === "setUi").map(({ args }) => args[0])).toContainEqual({ kit_gallery: false });
});

test("names, durations and tokens as they are read", () => {
  expect([titled("warm", "x"), titled("", "Deckhand"), titled(undefined, "System")]).toEqual(["Warm", "Deckhand", "System"]);
  expect([0, 59, 60, 754, 3600].map(duration)).toEqual(["0s", "59s", "1m 00s", "12m 34s", "60m 00s"]);
  expect([950, 8400, 184200].map(tokens)).toEqual(["0.9k", "8.4k", "184.2k"]);
});
