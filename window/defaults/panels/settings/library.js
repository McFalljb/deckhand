// Tool Library: who has what. A tool is on or off by default, and a place (Chats, or a project) can have it otherwise.
// It is looked through from either side: a tool with every place beside it, or a place with its tools; a project's own
// page (`project_tools`) is the second of these alone. What can be done with a tool itself is in tools.js.
//
// MCP servers and plugins are their agent's own, the same in every place, and are only shown.

import { Button, EmptyState, Icon, IconButton, Row, SearchInput, SegmentedControl, Stack, StatusPill, Tabs, Text } from "deckhand-ui";
import { body, detail, header, railRow, split, toolbar } from "../modals/chrome.js";
import { openFile } from "./files.js";
import { facts, harnessName, plural, titled } from "./model.js";
import { beside, button, group, line, note, paged, present, row, said, sighted, spot, toggle, wide } from "./parts.js";
import { EXTENSIONS, MCP, editProfile, profileDetails, shareSkill, skillDetails } from "./tools.js";

/** The kinds of tools: the catalog's name for each, ours, and an icon. The last two are in lists of the settings' own. */
export const KINDS = [
  ["skills", "Skills", "book-open"], ["subagents", "Subagents", "bot"], ["prompts", "Prompts", "square-terminal"], ["extensions", "Extensions", "blocks"],
  ["mcp", "MCP servers", "network"], ["plugins", "Plugins", "package"],
];
const [MCP_KIND, PLUGINS] = [4, 5];

/** What decided whether a tool is on, when it was a choice for that place. */
const OWN = ["workspace", "template"];
/** What decided it, when it was no choice, or is not known: it cannot be switched there. And why, in a few words. */
const FIXED = { missing: "Not here", unsupported: "Not supported", external: "Its agent's own", restricted: "Not allowed here", lock: "Locked", reading: "Reading…", unread: "Could not be read" };
/** What a running tab has of a tool. */
const RUNTIME = { confirmed_loaded: "Loaded", pending_reload: "Reload to use", restart_required: "Restart to use" };

/** What there is of a place that is none: what every project starts with. */
const DEFAULTS = { id: 0, name: "Defaults", cwd: "", icon: "layers" };
/** How many places are listed at first. */
const PLACES_PAGE = 50;

// ---- what is read ----

/** The tools of a catalog by their ids, and by kind in the order of their names. */
export function gathered(catalog) {
  const [byId, kinds] = [new Map(), new Map()];
  for (const tool of catalog?.tools ?? []) {
    byId.set(tool.resolution.id, tool);
    const { kind } = tool.resolution;
    kinds.get(kind)?.push(tool) ?? kinds.set(kind, [tool]);
  }
  for (const tools of kinds.values()) tools.sort((a, b) => a.name.localeCompare(b.name));
  return { byId, kinds };
}

/** The core's comparison, to look up: the column of a folder, what a tool is in each column, and how many choices of its own each has. */
export function spread({ workspaces = [], tools = [] }) {
  const own = workspaces.slice(1).map(() => 0);
  for (const { in: cells } of tools) cells.forEach(({ source }, i) => source === "workspace" && (own[i] += 1));
  return { at: new Map(workspaces.slice(1).map((cwd, i) => [cwd, i])), rows: new Map(tools.map(({ id, in: cells }) => [id, cells])), own };
}

/** Whether a tool has no default: one that is for some projects, or in one's own folder. */
const limited = ({ source }) => source === "restricted" || source === "missing";

/** Whether what a tool is differs by the place, whatever is chosen: that, and a prompt that came with an agent (`prompt:pi:go`), which gives way to a project's own (`prompt:go`). */
const varies = (v, { id, kind, source }) => limited({ source }) || (kind === "prompts" && v.tool(`prompt:${id.split(":")[2]}`)?.resolution.source === "missing");

/** What a tool is in a place: `{ on, source }`; `on` is `undefined` while that is not known, as before anything was compared. */
function cell(v, resolution, { id, cwd }) {
  if (!v.compared) return { on: undefined, source: "reading" };
  const column = v.compared.at.get(cwd);
  const own = column === undefined ? undefined : v.compared.rows.get(resolution.id)?.[column];
  if (own || !varies(v, resolution)) return own ?? { on: resolution.on, source: resolution.source };
  return (v.apart?.tool === resolution.id && v.apart.in.get(id)) || { on: undefined, source: "reading" };
}

/** The places to look for a tool in: one that is aside goes by the default, where there is one. */
const placesOf = (resolution, all) => (limited(resolution) ? all : all.filter(({ aside }) => !aside));

/** What a tool is in each of its places: `{ place, now }`. One that is aside is listed where the tool can be switched, or that could not be read. */
const cells = (v, resolution, all) =>
  placesOf(resolution, all)
    .map((place) => ({ place, now: cell(v, resolution, place) }))
    .filter(({ place, now }) => !place.aside || now.source === "unread" || !(now.source in FIXED));

const READING = "Reading where it is on…";
/** Why it is not known what a tool is in each of its places, those that are not listed too, since the last change; "" when it is. */
function unsettled(v, resolution) {
  const sources = placesOf(resolution, v.allPlaces()).map((place) => cell(v, resolution, place).source);
  const read = !varies(v, resolution) || (v.apart?.tool === resolution.id && v.apart.left === 0);
  if (!v.fresh || !read || sources.includes("reading")) return READING;
  return sources.includes("unread") ? "It could not be read in every place." : "";
}

/** Has the chosen tool read in each place that the comparison does not have, when the library's answer is not theirs. `again` false: only if a place has come since. What it gives back ends when they are read. */
export function locate(v, again = true) {
  const { resolution } = (v.by === "tool" && shown(v).tool) || /** @type {any} */ ({});
  if (resolution && varies(v, resolution)) {
    const places = placesOf(resolution, v.allPlaces()).filter(({ cwd }) => !v.compared?.at.has(cwd));
    if (again || places.some(({ id }) => !v.apart?.in.has(id))) return v.readApart(resolution.id, resolution.kind, places);
  } else Object.assign(v, { apart: null, apartGen: v.apartGen + 1 }); // what is still read for another one is not wanted
}

// ---- what is changed ----

const EXTENSION = "extension:";
/** The setting of one of Deckhand's own extensions for pi: what it is by default is that setting, not the catalog's. */
const settingOf = (id) => (id.startsWith(EXTENSION) ? EXTENSIONS.find((name) => name.replaceAll("_", "-") === id.slice(EXTENSION.length)) : undefined);

/** The command that switches a tool in some places: `[[place, mode]]`, place 0 for the default. That of an extension of Deckhand's is always alone. */
function changing(tool, choices) {
  const own = settingOf(tool);
  const [[place, mode]] = choices;
  if (own && place === 0) return { type: /** @type {const} */ ("set_pi_extension"), name: own.replaceAll("_", "-"), on: mode === "on" };
  return { type: /** @type {const} */ ("catalog_set_activations"), changes: choices.map(([place, mode]) => `${place}/${tool}=${mode}`) };
}
const change = (v, cx, tool, choice) => v.do(cx, changing(tool, [choice]));

/**
 * What has a tool `on` or `off` everywhere, or by the default wherever it was set (`inherit`), as it is known now:
 * the command, if there is anything to change, or why it cannot be done yet.
 */
function everywhere(v, id, mode) {
  const resolution = v.tool(id)?.resolution;
  const why = resolution ? unsettled(v, resolution) : READING;
  if (why) return { why };
  const free = cells(v, resolution, v.allPlaces()).filter(({ now }) => !(now.source in FIXED));
  const fixed = resolution.source in FIXED;
  const on = mode === "on";
  const byDefault = mode !== "inherit" && !fixed && resolution.on !== on;
  const others = free
    .filter(({ now }) => (mode === "inherit" ? now.source === "workspace" : (fixed || OWN.includes(now.source)) && now.on !== on))
    .map(({ place }) => [place.id, mode]);
  // the core has a history of the choices, and none of that default
  if (byDefault && others.length > 0 && settingOf(id)) return { why: `Switch its default ${mode} first: Undo is only for what is set for each place.` };
  const choices = [...(byDefault ? [[0, mode]] : []), ...others];
  return choices.length > 0 ? { command: changing(id, choices) } : {};
}

// ---- what is listed ----

/** @typedef {{ id: string, name: string, about: string, tool?: any, server?: any, plugin?: any }} Entry */

/** Every tool of a kind, the same way for all of them. @returns {Entry[]} */
function entries(v, kind) {
  if (kind === MCP_KIND) return (v.s.mcp_servers ?? []).map((server, i) => ({ id: `mcp-${i}`, name: server.name, about: facts(harnessName(server.harness), server.account), server }));
  if (kind === PLUGINS) return (v.s.plugins ?? []).map((plugin, i) => ({ id: `plugin-${i}`, name: plugin.name, about: facts(harnessName(plugin.harness), plugin.account), plugin }));
  const [id] = KINDS[kind];
  const said = new Map(id === "skills" ? (v.s.skills ?? []).filter(({ source }) => source !== "native").map(({ name, description }) => [`skill:${name}`, description]) : []);
  const profiles = id === "subagents" ? profilesOf(v) : null;
  const summed = (own = []) => (own.length > 1 ? `${own.length} projects each have their own` : own[0]?.profile.description);
  return v.ofKind(id).map((tool) => {
    const own = settingOf(tool.resolution.id);
    const item = own ? v.item(`pi_ext_${own}`) : {};
    return { id: tool.resolution.id, name: item.label ?? tool.name, about: said.get(tool.resolution.id) ?? summed(profiles?.(tool)) ?? item.hint ?? (tool.origin?.startsWith("/") ? tool.origin : ""), tool };
  });
}

/** A subagent's id in the catalog. */
const toolOf = ({ scope, id }) => (scope === "project" ? `profile:project:${id}` : `subagent:${id}`);

/**
 * The files of a subagent of the catalog, for whoever asks: `{ profile, i }`, `i` its number in the settings. Projects
 * that have one of the same name have the same id for it: a place has its own, and the library all of them.
 */
function profilesOf(v) {
  const library = v.project === 0;
  const byId = new Map();
  (v.s.subagent_profiles ?? []).forEach((profile, i) => {
    if (profile.archived) return; // it may have the name of one that is there
    const id = toolOf(profile);
    byId.get(id)?.push({ profile, i }) ?? byId.set(id, [{ profile, i }]);
  });
  return ({ origin, resolution }) => (byId.get(resolution.id) ?? []).filter(({ profile }) => library || profile.scope !== "project" || profile.path === origin);
}

/** Those of a list that a search leaves: each of its words is in the name, or what is said of it. */
const sifted = (list, words) => (words.length > 0 ? list.filter(({ id, name, about }) => words.every((word) => `${name} ${id} ${about}`.toLowerCase().includes(word))) : list);
const wordsOf = (state) => state.value().trim().toLowerCase().split(/\s+/).filter(Boolean);

/** What the list on the left has: of each kind the tools the search leaves, and which one is shown. */
function shown(v) {
  const words = wordsOf(v.finder);
  const kinds = KINDS.map((_, kind) => sifted(entries(v, kind), words));
  const own = kinds[v.kind].find(({ id }) => id === v.chosen);
  // (what the search leaves is shown at once, of whatever kind)
  const kind = own || kinds[v.kind].length > 0 || words.length === 0 ? v.kind : Math.max(0, kinds.findIndex((found) => found.length > 0));
  const entry = own ?? kinds[kind][0];
  return { words, kinds, kind, entry, tool: entry?.tool };
}

// ---- the list on the left ----

const pickTool = (v, cx, kind, chosen = "") => {
  v.set(cx, { kind, chosen, folded: false, unfolded: "", verified: null, visits: v.visits + 1 });
  locate(v);
};

/** Where a tool is on, as short as can be: how many of the places. */
function tally(v, resolution, places) {
  const there = cells(v, resolution, places).filter(({ now }) => now.source !== "missing");
  if (there.some(({ now }) => now.on === undefined)) return "Some";
  return `${there.filter(({ now }) => now.on).length}/${there.length}`;
}

function toolRow(v, places, kind, { id, name, tool }, selected) {
  const count = tool && tally(v, tool.resolution, places);
  return Row.new()
    .spacing("sm")
    .inset("lg", "xs")
    .label(count ? `${name}, on in ${count.replace("/", " of ")}` : name)
    .selected(selected)
    .on_click((_, cx) => void pickTool(v, cx, kind, id))
    .child(Text.new(name).weight(selected ? "medium" : "normal").flex_1().min_w_0())
    .children(count ? [Text.new(count).size("xs").ink("muted").flex_none()] : []);
}

function toolRows(v) {
  const { words, kinds, kind: open, entry } = shown(v);
  const places = v.allPlaces();
  return kinds.flatMap((list, kind) => {
    if (words.length > 0 && list.length === 0) return [];
    const unfolded = words.length > 0 || (kind === open && !v.folded);
    const press = (cx) => (words.length === 0 && kind === open ? v.set(cx, { folded: !v.folded }) : pickTool(v, cx, kind));
    return [
      railRow({ icon: unfolded ? "chevron-down" : "chevron-right", name: KINDS[kind][1], go: press }, Text.new(String(list.length)).size("xs").ink("muted")),
      ...(unfolded ? present(paged(v, `library-${kind}`, list, (one) => toolRow(v, places, kind, one, one === entry))) : []),
    ];
  });
}

function placeRows(v) {
  const query = v.projectSearch.value().trim().toLowerCase();
  return [DEFAULTS, ...v.places()]
    .filter(({ name, cwd }) => `${name}\n${cwd}`.toLowerCase().includes(query))
    .map(({ id, name, cwd, icon }) => {
      const own = v.compared?.own[v.compared.at.get(cwd)] ?? 0;
      return railRow({ icon, name, label: own > 0 ? `${name}, ${own} set here` : name, selected: id === v.placed, go: (cx) => v.turn(cx, { placed: id }) }, own > 0 && Text.new(`${own} set here`).size("xs").ink("muted").flex_none());
    });
}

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

/** The bar at the top, with the way back from the last change. */
const bar = (v, what, ...actions) =>
  header(v.cx,
    { id: "settings", ...what, close: () => v.shell.close() },
    v.undoable && IconButton.new("undo", "undo-2", "Undo last change").disabled(v.sending > 0).on_click((_, cx) => void v.undo(cx)),
    actions,
  );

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
        .child(Text.new(name).weight(open ? "medium" : "normal"))
        .children(about ? [Text.new(about).size("xs").ink("muted")] : []),
    );
  return Row.new().spacing("sm").inset("md", "xxs").child(words).children(present(controls));
}

/** That a place has it otherwise, or that it goes by the default; and the way back to that. */
const mark = (v, id, { source }, back) =>
  source === "workspace"
    ? [IconButton.new(`${id}-inherit`, "rotate-ccw", "Back to default").size("sm").disabled(!v.manages).on_click((_, cx) => void back(cx)), StatusPill.new("accent", "Set here")]
    : [Text.new(source === "template" ? "From its setup" : "Default").size("sm").ink("muted")];

/** Why a tool is on or off, in words. */
function because({ on, source, reason, global }) {
  const is = on ? "On" : "Off";
  if (source === "global") return `${is} by default${global && global !== "inherit" ? "" : ": it came that way"}.`;
  if (source === "workspace") return `${is} because it was set here.`;
  if (source === "template") return `${is} because the project's setup has it so.`;
  if (source === "lock") return `${is}, and locked: no project can have it otherwise.`;
  return `${titled(reason) || FIXED[source] || is}.`;
}

// ---- a tool, and every place ----

/** The switch of what a tool is by default. */
const defaultSwitch = (v, id, { resolution }) => toggle(id, resolution.on, (on, cx) => change(v, cx, resolution.id, [0, on ? "on" : "off"]), !v.manages || resolution.source in FIXED);

/** `limit`: it is for some projects only, which is not what keeps it from the others then. */
function placeOfTool(v, { resolution }, { place, now }, limit) {
  const id = `place-${place.id}`;
  const set = (mode) => (cx) => change(v, cx, resolution.id, [place.id, mode]);
  const why = now.source === "restricted" && resolution.source === "restricted" && !limit ? titled(resolution.reason) : FIXED[now.source];
  return entryRow(
    { icon: place.icon, name: place.name },
    why ? dimmed(why) : mark(v, id, now, set("inherit")),
    toggle(`${id}-on`, now.on, (on, cx) => set(on ? "on" : "off")(cx), !v.manages || Boolean(why)),
  );
}

const dimmed = (text) => Text.new(text).size("sm").ink("muted");

/** Where the settings have a tool: as a skill of Deckhand's (-1 for none), and as the files of a subagent. */
const origins = (v, tool) => ({
  skill: (v.s.skills ?? []).findIndex((one) => one.source !== "native" && `skill:${one.name}` === tool.resolution.id),
  profiles: profilesOf(v)(tool),
});

/** What changes which projects a tool is for, when it is for some only. */
function limitOf(v, tool) {
  const { skill, profiles } = origins(v, tool);
  const [one, edit] = skill >= 0 ? [v.s.skills[skill], shareSkill] : [profiles[0]?.profile, editProfile];
  return one?.projects?.length > 0 ? (cx) => edit(v, cx, one) : null;
}

/** What is known of a tool and done with it, for those that ask. */
function details(v, { tool, about }) {
  const { next_action } = tool.resolution;
  const { skill, profiles } = origins(v, tool);
  return group(
    "About it",
    "",
    skill >= 0 && skillDetails(v, undefined, v.s.skills[skill], `skill-${skill}`),
    profiles.map(({ profile, i }) => profileDetails(v, profile, `profile-${i}`)),
    skill < 0 && profiles.length === 0 && wide(note(facts(tool.owner && `From ${tool.owner}`, tool.origin || about)), tool.origin?.startsWith("/") && line(button("tool-open", "Open its file", (cx) => openFile(v, cx, tool.origin)))),
    wide(note(facts(because(tool.resolution), titled(next_action)))),
  );
}

function toolPage(v, kind, entry) {
  const { tool } = entry;
  const { resolution } = tool;
  const all = cells(v, resolution, v.allPlaces());
  const limit = limitOf(v, tool);
  // one in a project's own folder is in no other; and where it cannot be switched comes last
  const last = ({ now }) => Number(now.on !== undefined && now.source in FIXED);
  const places = all.filter(({ now }) => now.source !== "missing").toSorted((a, b) => last(a) - last(b));
  const own = places.filter(({ now }) => now.source === "workspace");
  const on = places.filter(({ now }) => now.on).length;
  const unread = places.filter(({ now }) => now.source === "unread").length;
  const reading = places.some(({ now }) => now.source === "reading");
  const fixed = resolution.source in FIXED;
  const bulk = (mode, label) => {
    const { why = "", command } = everywhere(v, resolution.id, mode);
    return Button.new(`everywhere-${mode}`)
      .label(label)
      .size("sm")
      .variant("ghost")
      .disabled(!v.manages || !command)
      .when(why !== "", (it) => it.tooltip(why))
      .on_click((_, cx) => void v.sweep(cx, () => everywhere(v, resolution.id, mode).command));
  };
  const open = v.unfolded === "about";
  return detail(
    bar(v, { icon: KINDS[kind][2], title: entry.name, about: entry.about }, IconButton.new("tool-more", "ellipsis", "Edit, and why it is on or off").selected(open).on_click((_, cx) => void v.unfold("about", cx))),
    toolbar(
      Text.new(reading ? READING : facts(`On in ${on} of ${places.length}`, unread > 0 && `${unread} could not be read`)).weight("medium").flex_1(),
      own.length > 0 && bulk("inherit", `Back to default (${own.length})`),
      bulk("on", "On everywhere"),
      bulk("off", "Off everywhere"),
    ),
    body(
      `library-${v.visits}`,
      [
        open && details(v, entry),
        !v.manages && note("Tools can be changed only at the Mac that Deckhand runs on."),
        resolution.source !== "missing" &&
          group("", "", entryRow({ icon: DEFAULTS.icon, name: "Default", about: limit ? "It is only for some projects." : `For new projects, Atlas, and wherever nothing else is set.${settingOf(resolution.id) ? " Undo does not take this back." : ""}` }, fixed && !limit && dimmed(titled(resolution.reason) || FIXED[resolution.source]), limit ? button("tool-limit", "Who gets it…", limit, { disabled: !v.manages }) : defaultSwitch(v, "default-on", tool))),
        group("Chats and projects", "", places.length === 0 && said("No projects yet."), paged(v, "places", places, (one) => placeOfTool(v, tool, one, Boolean(limit)), PLACES_PAGE)),
      ],
      "md",
    ),
  );
}

/** One of an agent's own: what it is, and how it is changed there. */
function outsidePage(v, kind, { id, name, about, server, plugin }) {
  const agent = harnessName((server ?? plugin).harness);
  const [, remove] = MCP[server?.harness] ?? [];
  return detail(
    bar(v, { icon: KINDS[kind][2], title: name, about }),
    body(`library-${v.visits}`, [
      group(
        "",
        "",
        server
          ? row(id, `${agent}'s own`, `${agent} has it in every project, and only it changes that.`, beside(server.origin?.startsWith("/") && button(`${id}-open`, "Open its file", (cx) => openFile(v, cx, server.origin)), remove && button(`${id}-remove`, "Copy remove command", (cx) => cx.write_to_clipboard(remove.replace("<name>", name)), { variant: "ghost" })))
          : row(id, `${plugin.enabled ? "On" : "Off"} in ${agent}`, plugin.harness === "claude" ? "The same in every project. Change it with /plugin in a Claude Code tab." : `The same in every project. Change it in ${agent}'s own settings.`, beside()),
      ),
    ]),
  );
}

// ---- a place, and its tools ----

/** A tool in a place: on or off there, or the way to have it there. */
function toolOfPlace(v, place, { name, about, tool }, i, add) {
  const { resolution } = tool;
  const id = `tool-${i}`;
  const why = FIXED[resolution.source] && (place.id === 0 || resolution.source === "restricted" ? titled(resolution.reason) || FIXED[resolution.source] : FIXED[resolution.source]);
  const set = (mode) => (cx) => change(v, cx, resolution.id, [place.id, mode]);
  const open = v.unfolded === id;
  return [
    entryRow(
      { name, about: facts(RUNTIME[resolution.runtime], about), label: `${name}: why it is ${resolution.on ? "on" : "off"}`, open, go: (cx) => v.unfold(id, cx) },
      why ? dimmed(why) : place.id > 0 && !add && mark(v, id, resolution, set("inherit")),
      add && !why ? Button.new(`${id}-add`).label("Add").icon("plus").size("sm").disabled(!v.manages).on_click((_, cx) => void set("on")(cx)) : toggle(`${id}-on`, resolution.on, (on, cx) => set(on ? "on" : "off")(cx), !v.manages || Boolean(why)),
    ),
    open && wide(note(because(resolution)), tool.origin && tool.origin !== about && note(tool.origin)),
  ];
}

/** What is a place's, and what else there is for it. */
function placeCards(v, place, kind, list) {
  const reading = !v.catalog && kind < MCP_KIND;
  if (v.catalog?.error && kind < MCP_KIND) return [said(v.catalog.error, "danger")];
  const none = reading ? "Reading them…" : wordsOf(v.finder).length > 0 ? "None that the search leaves." : "None.";
  if (kind >= MCP_KIND) {
    return [group("", "The agents keep these themselves, the same in every project.", list.length === 0 && said(none), paged(v, "place-tools", list, ({ name, about, plugin }) => entryRow({ name, about }, dimmed(plugin && !plugin.enabled ? "Off" : "On"))))];
  }
  const numbered = list.map((entry, i) => ({ entry, i, resolution: entry.tool.resolution })).filter(({ resolution }) => resolution.source !== "missing" || place.id === 0);
  if (place.id === 0) return [group("", "", list.length === 0 && said(none), paged(v, "place-tools", numbered, ({ entry, i }) => toolOfPlace(v, place, entry, i, false)))];
  const here = numbered.filter(({ resolution }) => resolution.on || OWN.includes(resolution.source));
  const others = numbered.filter(({ resolution }) => !resolution.on && !OWN.includes(resolution.source));
  return [
    group("", "", here.length === 0 && said(none), paged(v, "place-tools", here, ({ entry, i }) => toolOfPlace(v, place, entry, i, false))),
    others.length > 0 && group("From the library", "", paged(v, "place-others", others, ({ entry, i }) => toolOfPlace(v, place, entry, i, true))),
  ];
}

/** Whether agents leave out what they find by themselves, here or by default. */
function policy(v, { id }) {
  const { catalog } = v;
  if (!catalog || catalog.error) return null;
  const set = (cx, managed_only) => v.do(cx, { type: "catalog_set_policy", project_id: id, managed_only });
  const own = id > 0 && catalog.managed_only_here !== "inherit";
  return group(
    "",
    "",
    spot(
      "tools-policy",
      entryRow(
        { name: "Only what Deckhand assigns", about: "Agents leave out the tools they find by themselves." },
        id > 0 && mark(v, "tools-policy", { source: own ? "workspace" : "global" }, (cx) => set(cx, "inherit")),
        toggle("tools-policy-on", catalog.managed_only_effective, (on, cx) => set(cx, on ? "on" : "off"), !v.manages),
      ),
    ),
  );
}

/** How many tools of the catalog a place has, and how many of them it has otherwise than the default. */
export function counted(v) {
  let [on, own] = [0, 0];
  for (const [kind] of KINDS.slice(0, MCP_KIND)) for (const { resolution } of v.ofKind(kind)) (on += Number(resolution.on)), (own += Number(resolution.source === "workspace"));
  return { on, own, said: v.catalog?.tools ? facts(`${on} on`, own > 0 && `${own} set here`) : "" };
}

/** `tab`: the kind that is shown, and what shows another. */
function placePage(v, place, title, kind, turn, ...actions) {
  const words = wordsOf(v.finder);
  const lists = KINDS.map((_, one) => sifted(entries(v, one), words));
  const count = (one) => (place.id === 0 || one >= MCP_KIND ? lists[one] : lists[one].filter(({ tool }) => tool.resolution.on)).length;
  return detail(
    bar(v, { icon: place.icon, title, about: place.id === 0 ? "What every project starts with." : counted(v).said }, actions),
    toolbar(
      Tabs.new("place-kinds", KINDS.map(([, name], one) => `${name} ${count(one)}`)).index(kind).on_select((index, cx) => void turn(index, cx)),
      SearchInput.new(v.finder).label("Find a tool").flex_1().min_w(180),
    ),
    body(
      `library-${v.visits}`,
      sighted(v.sought, (cx) => v.set(cx, { sought: "" }), () => [!v.manages && note("Tools can be changed only at the Mac that Deckhand runs on."), ...placeCards(v, place, kind, lists[kind]), kind < MCP_KIND && policy(v, place)]),
      "md",
    ),
  );
}

/** The page of the Tool Library: what is chosen in the list on its left. */
export function library(v) {
  if (v.by === "place") {
    const place = v.placeAt(v.placed) ?? DEFAULTS;
    return placePage(v, place, place.name, v.kind, (kind, cx) => v.set(cx, { kind, chosen: "", unfolded: "", pages: {} }));
  }
  const { kind, entry, words } = shown(v);
  if (entry?.tool) return toolPage(v, kind, entry);
  if (entry) return outsidePage(v, kind, entry);
  const [, name, icon] = KINDS[kind];
  const text = v.catalog?.error || (words.length > 0 ? "Try another word." : v.catalog || kind >= MCP_KIND ? "Add one under “Add and edit tools”." : "Reading them…");
  return detail(bar(v, { icon, title: name }), EmptyState.new(v.catalog?.error ? "The tools cannot be read" : words.length > 0 ? "No matching tools" : `No ${name.toLowerCase()}`).icon(icon).description(text));
}

/** One project's tools, or those of Chats, and of no other. */
export function projectTools(v) {
  const { id, name } = v.planTarget;
  const place = v.placeAt(id);
  const all = Button.new("project-tools-library").label("Tool Library").icon("layers").variant("ghost").tooltip("Every project, and what each starts with").on_click((_, cx) => {
    v.show("library", cx);
  });
  if (!place) {
    return detail(
      bar(v, { icon: "wrench", title: "Tools" }, all),
      EmptyState.new(id ? `${name} is on another machine` : "Choose a project").icon("wrench").description(id ? "Its tools are set in the Deckhand there." : "Atlas has what is on by default. A project can have its own."),
    );
  }
  return placePage(
    v,
    { ...place, icon: "wrench" },
    `Tools in ${place.name}`,
    v.tab,
    (tab, cx) => v.set(cx, { tab, unfolded: "", pages: {} }),
    place.icon !== "message-circle" && IconButton.new("project-tools-settings", "settings", "Project settings").on_click((_, cx) => void v.pickProject(id, cx)),
    all,
  );
}
