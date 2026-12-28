// Tool Library: who has what. A tool is on or off by default, and a place (Chats, or a project) can have it otherwise.
// It is looked through from either side: a tool with every place beside it, or a place with its tools; a project's own
// page (`project_tools`) is the second of these alone. What can be done with a tool itself is in tools.js.
//
// MCP servers and plugins are their agent's own, the same in every place, and are only shown.

import { Button, EmptyState, Icon, IconButton, Row, SearchInput, SegmentedControl, Stack, StatusPill, Text } from "deckhand-ui";
import { body, detail, header, railRow, split, toolbar } from "../modals/chrome.js";
import { openFile } from "./files.js";
import { pageId } from "./harnesses.js";
import { TABS, barred, described, facts, harnessName, titled } from "./model.js";
import { beside, button, group, line, note, paged, pill, present, row, said, sighted, spot, tabs, toggle, wide } from "./parts.js";
import { MCP } from "./tools.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {import("../../lib/protocol.gen.js").ToolRow} ToolRow */
/** @typedef {import("../../lib/protocol.gen.js").Inherited} Inherited */
/** @typedef {import("../../lib/protocol.gen.js").PlacedChoice} PlacedChoice */
/** @typedef {import("../../lib/protocol.gen.js").Command} Command */
/** A place as the pages have it: `id` is the project's, `chats`, or 0 for what every project starts with. @typedef {{ id: string | 0, name: string, cwd: string, icon: string, aside?: boolean }} Place */
/** What a tool is somewhere, and what decided that. `on` is `undefined` while it is not known. @typedef {{ on: boolean | undefined, source: import("../../lib/protocol.gen.js").ToolRule | "reading" | "unread" }} Cell */
/** @typedef {{ id: string, name: string, about: string, row?: ToolRow, native?: import("../../lib/protocol.gen.js").NativeRow }} Entry */

/** The kinds of tools: the core's name for each, ours, and an icon. The last two are the agents' own. */
export const KINDS = [
  ["skills", "Skills", "book-open"], ["subagents", "Subagents", "bot"], ["prompts", "Prompts", "square-terminal"], ["extensions", "Extensions", "blocks"],
  ["mcp_server", "MCP servers", "network"], ["plugin", "Plugins", "package"],
];
const MCP_KIND = 4;

/** What decided whether a tool is on, when it was a choice for that place. */
const OWN = ["project", "template"];
/** What decided it, when it was no choice, or is not known: it cannot be switched there. And why, in a few words. */
const FIXED = { missing: "Not here", unsupported: "Not supported", external: "Its agent's own", restricted: "Not allowed here", lock: "Locked", reading: "Reading…", unread: "Could not be read" };
/** What a running tab has of a tool. */
const RUNTIME = { loaded: "Loaded", pending_reload: "Reload to use", restart_required: "Restart to use", unavailable: "Not available" };

/** What there is of a place that is none: what every project starts with. @type {Place} */
const DEFAULTS = { id: 0, name: "Defaults", cwd: "", icon: "layers" };
/** Chats have tools of their own, and are in no project. */
export const CHATS = { id: "chats", name: "Chats", cwd: "", icon: "message-circle", aside: false };
/** How many places are listed at first. */
const PLACES_PAGE = 50;

/** A place as the core has it. @param {string | 0} id @returns {import("../../lib/protocol.gen.js").ToolPlace} */
export const toPlace = (id) => (!id ? { default: true } : id === CHATS.id ? { chats: true } : { project: /** @type {import("../../lib/protocol.gen.js").ProjectId} */ (id) });
/** @param {import("../../lib/protocol.gen.js").ToolPlace} place @returns {string | 0} */
const idOf = (place) => ("project" in place ? place.project : "chats" in place ? CHATS.id : 0);

// ---- what is read ----

/**
 * What was read of the tools of a place, to look up: by their ids, and by kind in the order of their names. With `compare`
 * also what each is in every place (`cells`), and how many choices of its own a place has that has any (`own`).
 * @param {Partial<import("../../lib/protocol.gen.js").ToolsReply> & { error?: string }} reply
 */
export function gathered({ tools, managed_only, compare, error }) {
  const byId = /** @type {Map<string, ToolRow>} */ (new Map());
  const kinds = /** @type {Map<string, ToolRow[]>} */ (new Map());
  const cells = compare && /** @type {Map<string, Map<string | 0, Cell>>} */ (new Map());
  const own = /** @type {Map<string | 0, number>} */ (new Map());
  for (const tool of tools ?? []) {
    byId.set(tool.tool, tool);
    kinds.get(tool.kind)?.push(tool) ?? kinds.set(tool.kind, [tool]);
  }
  for (const list of kinds.values()) list.sort((a, b) => a.name.localeCompare(b.name));
  for (const { tool, place, on, why } of compare ?? []) {
    const [id, there] = [idOf(place), cells.get(tool) ?? new Map()];
    cells.set(tool, there.set(id, { on, source: why }));
    if (OWN.includes(why)) own.set(id, (own.get(id) ?? 0) + Number(why === "project"));
  }
  return { tools, managed_only, error, byId, kinds, cells, own };
}

/** What decided how a tool is in the place that was read. @param {ToolRow} row @returns {Cell["source"]} */
const sourceOf = ({ why, here }) => why ?? (here === "inherit" ? "global" : "project");

/** What a tool is in a place. One that the core did not tell is not known: it is never taken for the default. @param {Settings} v @param {ToolRow} row @param {Place} place @returns {Cell} */
const cell = (v, { tool }, { id }) => v.kit?.cells?.get(tool)?.get(id) ?? { on: undefined, source: v.fresh || v.kit?.error ? "unread" : "reading" };

/** What a tool is in each of its places. One that is aside is listed where it is not known, or where the tool can be switched though it has no default. @param {Settings} v @param {ToolRow} row @param {Place[]} all */
const cells = (v, row, all) =>
  all
    .map((place) => ({ place, now: cell(v, row, place) }))
    .filter(({ place, now }) => !place.aside || now.source === "unread" || (sourceOf(row) in FIXED && !(now.source in FIXED)));

const READING = "Reading where it is on…";
/** Why it is not known what a tool is in each of its places, those that are not listed too, since the last change; "" when it is. @param {Settings} v @param {ToolRow} row */
function unsettled(v, row) {
  if (!v.fresh || !v.views.projects) return READING;
  return v.allPlaces().some((place) => cell(v, row, place).on === undefined) ? "It could not be read in every place." : "";
}

// ---- what is changed ----

/** Deckhand's own extension that a tool is: what it is by default is a setting of its harness's, not the library's. @param {Settings} v @param {string} tool */
const settingOf = (v, tool) => v.views.settings?.extensions.find(({ extension }) => tool === `extension:${extension}`);

/** The command name that switches `tool` at `id`. @param {Settings} v @param {string} tool @param {string | 0} id */
const commandFor = (v, tool, id) => (id === 0 && settingOf(v, tool) ? "agent.extension" : "library.tool_activate");

/** The command that switches a tool in some places. That of an extension's default is always alone. @param {Settings} v @param {PlacedChoice[]} choices @returns {Command} */
function changing(v, choices) {
  const [{ tool, set, place }] = choices;
  const own = settingOf(v, tool);
  if (own && "default" in place) return { type: "agent.extension", harness: own.harness, extension: own.extension, on: set === "on" };
  return { type: "library.tool_activate", choices: /** @type {[PlacedChoice, ...PlacedChoice[]]} */ (choices) };
}
/** @param {Settings} v @param {Context} cx @param {string} tool @param {string | 0} id @param {Inherited} set */
const change = (v, cx, tool, id, set) => v.may(commandFor(v, tool, id)) && v.do(cx, changing(v, [{ tool, set, place: toPlace(id) }]));

/**
 * What has a tool `on` or `off` everywhere, or by the default wherever it was set (`inherit`), as it is known now:
 * the command, if there is anything to change, or why it cannot be done yet.
 * @param {Settings} v @param {string} tool @param {Inherited} set
 * @returns {{ why?: string, command?: Command }}
 */
function everywhere(v, tool, set) {
  const row = v.kit?.byId.get(tool);
  const ownExt = Boolean(settingOf(v, tool));
  if (!ownExt) {
    const why = barred(v, "library.tool_activate") || (row ? unsettled(v, row) : READING);
    if (why) return { why };
  } else {
    const why = row ? unsettled(v, row) : READING;
    if (why) return { why };
  }
  const fixed = sourceOf(row) in FIXED;
  const on = set === "on";
  const byDefault = set !== "inherit" && !fixed && row.on !== on;
  const others = cells(v, row, v.allPlaces())
    .filter(({ now }) => !(now.source in FIXED) && (set === "inherit" ? now.source === "project" : (fixed || OWN.includes(now.source)) && now.on !== on))
    .map(({ place }) => ({ tool, set, place: toPlace(place.id) }));
  // the core has a history of the choices, and none of that default
  if (byDefault && others.length > 0 && ownExt) return { why: `Switch its default ${set} first: Undo is only for what is set for each place.` };
  const choices = [...(byDefault ? [{ tool, set, place: toPlace(0) }] : []), ...others];
  if (choices.length === 0) return {};
  const cmd = changing(v, choices);
  const denied = barred(v, cmd.type);
  return denied ? { why: denied } : { command: cmd };
}

// ---- what is listed ----

/** Every tool of a kind, the same way for all of them. @param {Settings} v @param {number} kind @returns {Entry[]} */
function entries(v, kind) {
  const [id] = KINDS[kind];
  const { library } = v.views;
  if (kind >= MCP_KIND) return (library?.native ?? []).filter((one) => one.kind === id).map((native, i) => ({ id: `${id}-${i}`, name: native.name, about: facts(harnessName(pageId(native.harness)), native.account), native }));
  const skills = new Map(id === "skills" ? library?.skills.map((skill) => [`skill:${skill.skill}`, skill.description]) : []);
  const profiles = id === "subagents" ? profilesOf(v) : () => [];
  return (v.kit?.kinds.get(id) ?? []).map((row) => {
    const own = settingOf(v, row.tool);
    const words = own ? described(`pi_ext_${own.extension.replaceAll("-", "_")}`) : {};
    const its = profiles(row);
    const about = its.length > 1 ? `${its.length} projects each have their own` : (skills.get(row.tool) ?? its[0]?.fields.description ?? words.hint);
    return { id: row.tool, name: words.label ?? row.name, about: about ?? (row.origin?.startsWith("/") ? row.origin : ""), row };
  });
}

/**
 * The files of a subagent, for whoever asks. Projects that have one of the same name have the same id for it: a place has
 * its own, and the library all of them.
 * @param {Settings} v
 */
function profilesOf(v) {
  const byId = /** @type {Map<string, import("../../lib/protocol.gen.js").ProfileRow[]>} */ (new Map());
  for (const profile of v.views.library?.profiles ?? []) {
    const { role, scope, archived } = profile;
    if (archived || (v.project !== 0 && scope.kind === "project" && scope.project !== v.project)) continue; // (an archived one may have the name of one that is there)
    const id = scope.kind === "project" ? `profile:project:${role}` : `subagent:${role}`;
    byId.get(id)?.push(profile) ?? byId.set(id, [profile]);
  }
  return (/** @type {ToolRow} */ { tool }) => byId.get(tool) ?? [];
}

/** Why a list of a kind has nothing: it is not known yet, or could not be read. "" when it is known. @param {Settings} v @param {number} kind */
function unknown(v, kind) {
  const { library } = v.views;
  if (kind >= MCP_KIND) return !library ? "Not read yet" : library.refreshing && library.native.length === 0 ? "Reading them…" : "";
  if (!v.kit) return v.views.offline ? "Not read yet" : "Reading them…";
  return v.kit.error || (v.kit.tools?.length === 0 && v.views.tools?.problem) || "";
}
/** @param {Settings} v @param {number} kind */
const failed = (v, kind) => kind < MCP_KIND && Boolean(v.kit) && unknown(v, kind) !== "";

/** Those of a list that a search leaves: each of its words is in the name, or what is said of it. @param {Entry[]} list @param {string[]} words */
const sifted = (list, words) => (words.length > 0 ? list.filter(({ id, name, about }) => words.every((word) => `${name} ${id} ${about}`.toLowerCase().includes(word))) : list);
const wordsOf = (/** @type {{ value(): string }} */ state) => state.value().trim().toLowerCase().split(/\s+/).filter(Boolean);

/** What the list on the left has: of each kind the tools the search leaves, and which one is shown. @param {Settings} v */
function shown(v) {
  const words = wordsOf(v.finder);
  const kinds = KINDS.map((_, kind) => sifted(entries(v, kind), words));
  const own = kinds[v.kind].find(({ id }) => id === v.chosen);
  // (what the search leaves is shown at once, of whatever kind)
  const kind = own || kinds[v.kind].length > 0 || words.length === 0 ? v.kind : Math.max(0, kinds.findIndex((found) => found.length > 0));
  return { words, kinds, kind, entry: own ?? kinds[kind][0] };
}

// ---- the list on the left ----

/** @param {Settings} v @param {Context} cx @param {number} kind */
const pickTool = (v, cx, kind, chosen = "") => v.set(cx, { kind, chosen, folded: false, unfolded: "", verified: null, original: null, visits: v.visits + 1 });

/** Where a tool is on, as short as can be: how many of the places. @param {Settings} v @param {ToolRow} row @param {Place[]} places */
function tally(v, row, places) {
  const there = cells(v, row, places).filter(({ now }) => now.source !== "missing");
  if (there.some(({ now }) => now.on === undefined)) return "Some";
  return `${there.filter(({ now }) => now.on).length}/${there.length}`;
}

/** @param {Settings} v @param {Place[]} places @param {number} kind @param {Entry} entry @param {boolean} selected */
function toolRow(v, places, kind, { id, name, row }, selected) {
  const count = row && tally(v, row, places);
  return Row.new()
    .spacing("sm")
    .inset("lg", "xs")
    .label(count ? `${name}, on in ${count.replace("/", " of ")}` : name)
    .selected(selected)
    .on_click((_, cx) => void pickTool(v, cx, kind, id))
    .child(Text.new(name).weight(selected ? "medium" : "normal").flex_1().min_w_0())
    .children(count ? [Text.new(count).size("xs").ink("muted").flex_none()] : []);
}

/** @param {Settings} v */
function toolRows(v) {
  const { words, kinds, kind: open, entry } = shown(v);
  const places = v.allPlaces();
  return kinds.flatMap((list, kind) => {
    if (words.length > 0 && list.length === 0) return [];
    const unfolded = words.length > 0 || (kind === open && !v.folded);
    const press = (/** @type {Context} */ cx) => (words.length === 0 && kind === open ? v.set(cx, { folded: !v.folded }) : pickTool(v, cx, kind));
    return [
      railRow({ icon: unfolded ? "chevron-down" : "chevron-right", name: KINDS[kind][1], go: press }, Text.new(unknown(v, kind) ? "–" : String(list.length)).size("xs").ink("muted")),
      ...(unfolded ? present(paged(v, `library-${kind}`, list, (one) => toolRow(v, places, kind, one, one === entry))) : []),
    ];
  });
}

/** @param {Settings} v */
function placeRows(v) {
  const query = v.projectSearch.value().trim().toLowerCase();
  return [DEFAULTS, ...v.places()]
    .filter(({ name, cwd }) => `${name}\n${cwd}`.toLowerCase().includes(query))
    .map(({ id, name, icon }) => {
      const own = v.kit?.own.get(id) ?? 0;
      return railRow({ icon, name, label: own > 0 ? `${name}, ${own} set here` : name, selected: id === v.placed, go: (cx) => v.turn(cx, { placed: id }) }, own > 0 && Text.new(`${own} set here`).size("xs").ink("muted").flex_none());
    });
}

/** @param {Settings} v */
export function libraryRail(v) {
  const byTool = v.by === "tool";
  const by = SegmentedControl.new("library-by", ["By tool", "By project"])
    .index(byTool ? 0 : 1)
    .on_select((index, cx) => {
      v.turn(cx, { by: index === 0 ? "tool" : "place" });
    });
  const query = (byTool ? v.finder : v.projectSearch).value().trim();
  const rows = [
    ...(query ? [] : [railRow({ icon: "arrow-left", name: "All settings", go: (cx) => v.show("appearance", cx) }), railRow({ icon: "pencil", name: "Add and edit tools", go: (cx) => v.show("tools", cx) })]),
    ...(byTool ? toolRows(v) : placeRows(v)),
  ];
  return rows.reduce((shell, one) => shell.row(one), split("settings-library", byTool ? v.finder : v.projectSearch).filter(by)).empty_list(byTool ? "No matching tools" : "No matching projects", "Try another word.");
}

// ---- the pieces of both sides ----

/** The bar at the top, with the way back from the last change. @param {Settings} v @param {{ icon: string, title: string, about?: string }} what */
const bar = (v, what, ...actions) =>
  header(v.cx,
    { id: "settings", ...what, close: () => v.shell.close() },
    v.undoable && IconButton.new("undo", "undo-2", "Undo last change").disabled(!v.may("ledger.undo")).on_click((_, cx) => void v.undo(cx)),
    actions,
  );

/** Opens a tool where it is edited: under "Add and edit tools", with only it listed. @param {Settings} v @param {Context} cx @param {string} tab @param {string} name */
function edit(v, cx, tab, name) {
  v.finder.set_value(name);
  v.tabs = { ...v.tabs, tools: TABS.tools.indexOf(tab) };
  v.show("tools", cx);
}

/** One line of a card: a name, what is said of it, and its controls. With `go` a press on the name does something. */
function entryRow({ icon = "", name, about = "", label = name, go = null, open = false }, ...controls) {
  const words = Row.new()
    .spacing("sm")
    .flex_1()
    .min_w_0()
    .inset("xs", about ? "xxs" : "xs")
    .when(Boolean(go), (it) => it.label(label).on_click((_, cx) => void go(cx)))
    .children(present([icon && Icon.new(icon).ink("muted")]))
    .child(
      Stack.new()
        .flex_1()
        .min_w_0()
        .child(Text.new(name).weight(open ? "medium" : "normal").wrap())
        .children(about ? [Text.new(about).size("xs").ink("muted").wrap()] : []),
    );
  return Row.new().spacing("sm").inset("md", "xxs").child(words).children(present(controls));
}

/** That a place has it otherwise, or that it goes by the default; and the way back to that. @param {boolean} can @param {string} id @param {string} source @param {(cx: Context) => unknown} back */
const mark = (can, id, source, back) =>
  source === "project"
    ? [IconButton.new(`${id}-inherit`, "rotate-ccw", "Back to default").size("sm").disabled(!can).on_click((_, cx) => void back(cx)), StatusPill.new("accent", "Set here")]
    : [Text.new(source === "template" ? "From its setup" : "Default").size("sm").ink("muted")];

const dimmed = (/** @type {string} */ text) => Text.new(text).size("sm").ink("muted");

/** Why a tool is on or off, in words. @param {ToolRow} row */
function because(row) {
  const [is, source] = [row.on ? "On" : "Off", sourceOf(row)];
  if (source === "global") return `${is} by default${row.everywhere !== "inherit" ? "" : ": it came that way"}.`;
  if (source === "project") return `${is} because it was set here.`;
  if (source === "template") return `${is} because the project's setup has it so.`;
  if (source === "lock") return `${is}, and locked: no project can have it otherwise.`;
  return `${titled(row.reason) || FIXED[source] || is}.`;
}

// ---- a tool, and every place ----

/** `limit`: it is for some projects only, which is not what keeps it from the others then. @param {Settings} v @param {ToolRow} row @param {{ place: Place, now: Cell }} there @param {boolean} limit @param {boolean} can */
function placeOfTool(v, row, { place, now }, limit, can) {
  const id = `place-${place.id}`;
  const why = now.source === "restricted" && sourceOf(row) === "restricted" && !limit ? titled(row.reason) || FIXED.restricted : FIXED[now.source];
  return entryRow(
    { icon: place.icon, name: place.name },
    why ? dimmed(why) : mark(can, id, now.source, (cx) => change(v, cx, row.tool, place.id, "inherit")),
    toggle(`${id}-on`, now.on, (on, cx) => change(v, cx, row.tool, place.id, on ? "on" : "off"), !can || Boolean(why)),
  );
}

/** Where a tool is kept: as a skill of Deckhand's, or as the files of a subagent. @param {Settings} v @param {ToolRow} row */
const origins = (v, row) => ({ skill: v.views.library?.skills.find(({ skill }) => `skill:${skill}` === row.tool), profiles: profilesOf(v)(row) });

/** What changes which projects a tool is for, when it is for some only. @param {Settings} v @param {ToolRow} row @returns {((cx: Context) => void) | null} */
function limitOf(v, row) {
  const { skill, profiles } = origins(v, row);
  const [its, tab, name] = skill ? [skill.scope, "Skills & prompts", skill.skill] : [profiles[0]?.fields.projects, "Subagents", profiles[0]?.role];
  return its && "projects" in its && its.projects?.length > 0 ? (cx) => edit(v, cx, tab, name) : null;
}

/** A subagent's file. One that came with Deckhand is a starting point: whether the user changed it, what it came with, and the way back to that. @param {Settings} v @param {import("../../lib/protocol.gen.js").ProfileRow} profile @param {number} i */
function profileOf(v, profile, i) {
  const { role, scope, builtin, customized, hash, path, fields } = profile;
  const id = `profile-${i}`;
  const name = profile.title ?? role;
  const { original } = v;
  const looked = builtin && customized && original?.role === role ? original : null;
  const look = (/** @type {Context} */ cx) =>
    looked
      ? v.set(cx, { original: null })
      : v.load(cx, { type: "agent.profile.list", edit: role }, (/** @type {Partial<import("../../lib/protocol.gen.js").AgentProfileListReply>} */ { profiles = [] }, cx) => v.set(cx, { original: profiles.find((one) => one.role === role && one.builtin) ?? null }));
  return wide(
    note(facts(name, "project" in scope && v.views.projects?.[scope.project]?.name, path, fields.model && `Model: ${fields.model}`)),
    builtin && note(customized ? "It came with Deckhand, and you changed it: an update leaves yours as it is." : "It came with Deckhand, as a starting point: change it as you like. An update brings the text of the new version."),
    line(
      builtin && pill(customized ? ["info", "You changed it"] : ["neutral", "Starting point"]),
      button(`${id}-edit`, "Edit…", (cx) => edit(v, cx, "Subagents", role)),
      builtin && customized && [
        button(`${id}-original`, looked ? "Hide what it comes with" : "What it comes with", look, { variant: "ghost", disabled: !v.may("agent.profile.list") }),
        button(
          `${id}-reset`,
          "Set it back…",
          (cx) => v.confirm(cx, { title: `Set ${name} back?`, message: "Your prompt and rules are replaced by the ones this version of Deckhand comes with.", label: "Set it back", command: { type: "agent.profile.set", role, scope, reset: true, ...(hash && { hash }) } }),
          { variant: "ghost", disabled: !v.may("agent.profile.set") },
        ),
      ],
    ),
    looked && (looked.default_text === undefined ? note("What it comes with could not be read.", "danger") : [note("This version of Deckhand comes with:"), Text.new(looked.default_text).size("sm").mono().wrap()]),
  );
}

/** What is known of a tool and done with it, for those that ask. @param {Settings} v @param {Entry} entry */
function details(v, { row, about }) {
  const { skill, profiles } = origins(v, row);
  return group(
    "About it",
    "",
    skill &&
      wide(
        note(facts(skill.path, skill.version > 0 && `Version ${skill.version}`, skill.status !== "active" && titled(skill.status), skill.locked && "Locked", skill.files.changed && "Files changed since you trusted them")),
        line(button("skill-edit", "Edit…", (cx) => edit(v, cx, "Skills & prompts", skill.skill))),
      ),
    profiles.map((profile, i) => profileOf(v, profile, i)),
    !skill && profiles.length === 0 && wide(note(facts(row.owner && `From ${row.owner}`, row.origin || about)), row.origin?.startsWith("/") && line(button("tool-open", "Open its file", (cx) => openFile(v, cx, row.origin), { disabled: !v.may("file.open") }))),
    wide(note(facts(because(row), titled(row.next_step)))),
  );
}

/** @param {Settings} v @param {number} kind @param {Entry} entry */
function toolPage(v, kind, entry) {
  const { row } = entry;
  const all = cells(v, row, v.allPlaces());
  const limit = limitOf(v, row);
  const why = barred(v, "library.tool_activate") || (settingOf(v, row.tool) ? barred(v, "agent.extension") : "");
  const can = v.may("library.tool_activate");
  const canDefault = v.may(commandFor(v, row.tool, 0));
  // one in a project's own folder is in no other; and where it cannot be switched comes last
  const last = (/** @type {{ now: Cell }} */ { now }) => Number(now.on !== undefined && now.source in FIXED);
  const places = all.filter(({ now }) => now.source !== "missing").toSorted((a, b) => last(a) - last(b));
  const count = (/** @type {(now: Cell) => boolean} */ of) => places.filter(({ now }) => of(now)).length;
  const [own, unread] = [count(({ source }) => source === "project"), count(({ source }) => source === "unread")];
  const fixed = FIXED[sourceOf(row)];
  const bulk = (/** @type {Inherited} */ set, /** @type {string} */ label) => {
    const { why = "", command } = everywhere(v, row.tool, set);
    return Button.new(`everywhere-${set}`)
      .label(label)
      .size("sm")
      .variant("ghost")
      .disabled(!command || !v.may(command.type))
      .when(why !== "", (it) => it.tooltip(why))
      .on_click((_, cx) => void v.sweep(cx, row.tool, () => everywhere(v, row.tool, set).command));
  };
  return detail(
    bar(v, { icon: KINDS[kind][2], title: entry.name, about: entry.about }, IconButton.new("tool-more", "ellipsis", "Edit, and why it is on or off").selected(v.unfolded === "about").on_click((_, cx) => void v.unfold("about", cx))),
    toolbar(
      Text.new(count(({ source }) => source === "reading") > 0 || !v.views.projects ? READING : facts(`On in ${count(({ on }) => on)} of ${places.length}`, unread > 0 && `${unread} could not be read`)).weight("medium").wrap().flex_1().flex_basis(140).min_w_0(),
      line(own > 0 && bulk("inherit", `Back to default (${own})`), bulk("on", "On everywhere"), bulk("off", "Off everywhere")),
    ),
    body(
      `library-${v.visits}`,
      [
        v.unfolded === "about" && details(v, entry),
        why && note(why),
        sourceOf(row) !== "missing" &&
          group("", "", entryRow({ icon: DEFAULTS.icon, name: "Default", about: limit ? "It is only for some projects." : `For new projects, Atlas, and wherever nothing else is set.${settingOf(v, row.tool) ? " Undo does not take this back." : ""}` }, fixed && !limit && dimmed(titled(row.reason) || fixed), limit ? button("tool-limit", "Who gets it…", limit) : toggle("default-on", row.on, (on, cx) => change(v, cx, row.tool, 0, on ? "on" : "off"), !canDefault || Boolean(fixed)))),
        group("Chats and projects", "", paged(v, "places", places, (one) => placeOfTool(v, row, one, Boolean(limit), can), PLACES_PAGE)),
      ],
      "md",
    ),
  );
}

/** One of an agent's own: what it is, and how it is changed there. @param {Settings} v @param {number} kind @param {Entry} entry */
function outsidePage(v, kind, { id, name, about, native: { harness, path, on } }) {
  const agent = harnessName(pageId(harness));
  const [, remove] = (kind === MCP_KIND && MCP[harness]) || [];
  return detail(
    bar(v, { icon: KINDS[kind][2], title: name, about }),
    body(`library-${v.visits}`, [
      group(
        "",
        "",
        kind === MCP_KIND
          ? row(id, `${agent}'s own`, `${agent} has it in every project, and only it changes that.`, line(path && button(`${id}-open`, "Open its file", (cx) => openFile(v, cx, path), { disabled: !v.may("file.open") }), remove && button(`${id}-remove`, "Copy remove command", (cx) => cx.write_to_clipboard(remove.replace("<name>", name)), { variant: "ghost" })))
          : row(id, `${stateOf(on)} in ${agent}`, harness === "claude" ? "The same in every project. Change it with /plugin in a Claude Code tab." : `The same in every project. Change it in ${agent}'s own settings.`, beside()),
      ),
    ]),
  );
}
/** What an agent's own is, when the core knows. @param {boolean | undefined} on */
const stateOf = (on) => (on === undefined ? "Not known whether it is on" : on ? "On" : "Off");

// ---- a place, and its tools ----

/** A tool in a place: on or off there, or the way to have it there. @param {Settings} v @param {Place} place @param {Entry} entry @param {number} i @param {boolean} add @param {boolean} can */
function toolOfPlace(v, place, { name, about, row }, i, add, can) {
  const id = `tool-${i}`;
  const source = sourceOf(row);
  const why = FIXED[source] && (place.id === 0 || source === "restricted" ? titled(row.reason) || FIXED[source] : FIXED[source]);
  const set = (/** @type {Inherited} */ to) => (/** @type {Context} */ cx) => change(v, cx, row.tool, place.id, to);
  const may = v.may(commandFor(v, row.tool, place.id));
  const open = v.unfolded === id;
  return [
    entryRow(
      { name, about: facts(RUNTIME[row.state], about), label: `${name}: why it is ${row.on ? "on" : "off"}`, open, go: (cx) => v.unfold(id, cx) },
      why ? dimmed(why) : place.id !== 0 && !add && mark(may, id, source, set("inherit")),
      add && !why ? Button.new(`${id}-add`).label("Add").icon("plus").size("sm").disabled(!may).on_click((_, cx) => void set("on")(cx)) : toggle(`${id}-on`, row.on, (on, cx) => set(on ? "on" : "off")(cx), !may || Boolean(why)),
    ),
    open && wide(note(because(row)), row.origin && row.origin !== about && note(row.origin)),
  ];
}

/** What is a place's, and what else there is for it. @param {Settings} v @param {Place} place @param {number} kind @param {Entry[]} list @param {boolean} can */
function placeCards(v, place, kind, list, can) {
  const why = unknown(v, kind);
  if (failed(v, kind)) return [said(why, "danger")];
  const none = why || (wordsOf(v.finder).length > 0 ? "None that the search leaves." : "None.");
  if (kind >= MCP_KIND) {
    return [group("", "The agents keep these themselves, the same in every project.", list.length === 0 && said(none), paged(v, "place-tools", list, ({ name, about, native }) => entryRow({ name, about }, dimmed(kind === MCP_KIND ? "On" : stateOf(native.on)))))];
  }
  const numbered = list.map((entry, i) => ({ entry, i, source: sourceOf(entry.row) })).filter(({ source }) => source !== "missing" || place.id === 0);
  const isHere = (/** @type {typeof numbered[number]} */ { entry, source }) => place.id === 0 || entry.row.on || OWN.includes(source);
  const [here, others] = [numbered.filter(isHere), numbered.filter((one) => !isHere(one))];
  return [
    group("", "", here.length === 0 && said(none), paged(v, "place-tools", here, ({ entry, i }) => toolOfPlace(v, place, entry, i, false, can))),
    others.length > 0 && group("From the library", "", paged(v, "place-others", others, ({ entry, i }) => toolOfPlace(v, place, entry, i, true, can))),
  ];
}

/** Whether agents leave out what they find by themselves, here or by default. (The core has none for Chats: they go by the default.) @param {Settings} v @param {Place} place */
function policy(v, { id }) {
  const now = v.kit?.managed_only;
  if (!now) return v.sought === "tools-policy" ? spot("tools-policy", note("Only what Deckhand assigns · Not read yet")) : null;
  const place = toPlace(id);
  const can = v.may("library.tool_policy");
  const set = (/** @type {Context} */ cx, /** @type {Inherited} */ managed_only) => "chats" in place || (can && v.do(cx, { type: "library.tool_policy", managed_only, place }));
  return group(
    "",
    "",
    spot(
      "tools-policy",
      entryRow(
        { name: "Only what Deckhand assigns", about: "Agents leave out the tools they find by themselves." },
        id !== 0 && mark(can, "tools-policy", now.here === "inherit" ? "global" : "project", (cx) => set(cx, "inherit")),
        toggle("tools-policy-on", id === 0 ? now.everywhere : now.on, (on, cx) => set(cx, on ? "on" : "off"), !can || "chats" in place),
      ),
    ),
  );
}

/** How many tools of the library a place has, and how many of them it has otherwise than the default. @param {Settings} v */
function counted({ kit }) {
  const own = kit?.tools?.filter((row) => sourceOf(row) === "project").length;
  return kit?.tools ? facts(`${kit.tools.filter(({ on }) => on).length} on`, own > 0 && `${own} set here`) : "";
}

/** `kind`: the one that is shown, and `turn` shows another. @param {Settings} v @param {Place} place @param {string} title @param {number} kind @param {(kind: number, cx: Context) => void} turn */
function placePage(v, place, title, kind, turn, ...actions) {
  const words = wordsOf(v.finder);
  const lists = KINDS.map((_, one) => sifted(entries(v, one), words));
  const count = (/** @type {number} */ one) => (unknown(v, one) ? "–" : (place.id === 0 || one >= MCP_KIND ? lists[one] : lists[one].filter(({ row }) => row.on)).length);
  const why = barred(v, "library.tool_activate");
  return detail(
    bar(v, { icon: place.icon, title, about: place.id === 0 ? "What every project starts with." : counted(v) }, actions),
    toolbar(
      tabs("place-kinds", KINDS.map(([, name], one) => `${name} ${count(one)}`), kind, turn, v.compact),
      SearchInput.new(v.finder).label("Find a tool").flex_1().min_w(180),
    ),
    body(
      `library-${v.visits}`,
      sighted(v.sought, (cx) => v.set(cx, { sought: "" }), () => [why && note(why), ...placeCards(v, place, kind, lists[kind], v.may("library.tool_activate")), kind < MCP_KIND && policy(v, place)]),
      "md",
    ),
  );
}

/** The page of the Tool Library: what is chosen in the list on its left. @param {Settings} v */
export function library(v) {
  if (v.by === "place") {
    const place = v.placeAt(v.placed) ?? DEFAULTS;
    return placePage(v, place, place.name, v.kind, (kind, cx) => v.set(cx, { kind, chosen: "", unfolded: "", pages: {} }));
  }
  const { kind, entry, words } = shown(v);
  if (entry) return (entry.row ? toolPage : outsidePage)(v, kind, entry);
  const [, name, icon] = KINDS[kind];
  const why = unknown(v, kind);
  const title = failed(v, kind) ? "The tools cannot be read" : why ? name : words.length > 0 ? "No matching tools" : `No ${name.toLowerCase()}`;
  return detail(bar(v, { icon, title: name }), EmptyState.new(title).icon(icon).description(why || (words.length > 0 ? "Try another word." : "Add one under “Add and edit tools”.")));
}

/** One project's tools, or those of Chats, and of no other. @param {Settings} v */
export function projectTools(v) {
  const { id, name } = v.planTarget;
  const place = v.placeAt(id);
  const all = Button.new("project-tools-library").label("Tool Library").icon("layers").variant("ghost").tooltip("Every project, and what each starts with").on_click((_, cx) => {
    v.show("library", cx);
  });
  if (!place) {
    const read = v.views.projects !== undefined;
    return detail(
      bar(v, { icon: "wrench", title: "Tools" }, all),
      EmptyState.new(!read ? "Not read yet" : id ? `${name} is on another machine` : "Choose a project").icon("wrench").description(!read ? "Which projects there are comes from Deckhand's core." : id ? "Its tools are set in the Deckhand there." : "Atlas has what is on by default. A project can have its own."),
    );
  }
  return placePage(
    v,
    { ...place, icon: "wrench" },
    `Tools in ${place.name}`,
    v.tab,
    (tab, cx) => v.set(cx, { tab, unfolded: "", pages: {} }),
    place.id !== CHATS.id && IconButton.new("project-tools-settings", "settings", "Project settings").on_click((_, cx) => void v.pickProject(id, cx)),
    all,
  );
}
