// What the work area shows of the core's views, as plain functions of them: the session on screen, its panes and its tabs.
// Nothing here draws or sends.

import { plural } from "../../lib/words.js";
import { byUse, harnessName, iconOf as harnessIcon, isAtlas, runsIn, statusOf, titleOf as sessionTitle } from "../modals/parts.js";

/** @import { AgentRow, DocTab, Outcome, PaneId, PaneLayout, SessionRow, SplitId, TabId, TabRow } from "../../lib/protocol.gen.js" */
/** @import { DeckhandState, PanelCommand } from "../../lib/store.js" */

/**
 * A tab with what is drawn of it: its row, its agent's and its document's in one flat record, for `sameRows`. `agent` is missing for
 * a tab that has none, and `state` is `undefined` while the agent isn't known, which is while it starts.
 * @typedef {ReturnType<typeof factsOf>} Tab
 */
/** A pane with its tabs, in the strip's order. Without the core's word on the panes there is one, whose id is "". @typedef {{ id: PaneId | "", active: TabId | "", tabs: Tab[] }} Pane */
/** @typedef {NonNullable<ReturnType<typeof sessionOf>>} Session */
/** @typedef {"left" | "right" | "up" | "down"} Side */

const NONE = Object.freeze([]);
/** An id of another machine's says which: `ses_3@00000000000000a2`; "" for this one. @param {string} id */
const machineOfId = (id) => id.split("@")[1] ?? "";
/** @param {string} path */
export const nameIn = (path) => path.replace(/[/\\]+$/, "").split(/[/\\]/).pop();
/** `watch`'s equality of a list of flat records. */
export const sameRows = (a, b) => a.length === b.length && a.every((one, i) => Object.keys({ ...one, ...b[i] }).every((key) => Object.is(one[key], b[i][key])));

// ---- the session on screen ----

/** Atlas's own while Atlas is over the others. @param {DeckhandState} s */
export const shownId = ({ views: { desk, atlas } }) => (desk?.atlas_open ? atlas?.session : desk?.session);

/** Whether nobody knows yet what is on screen: that isn't the same as nothing. @param {DeckhandState} s */
export const isUnread = (s) => {
  const { desk, atlas, sessions, tabs } = s.views;
  return !desk || !sessions || (desk.atlas_open && !atlas) || Boolean(shownId(s) && !tabs);
};

/** Whether the harness can do it, by its adapter's word. Without one the core decides. @param {DeckhandState["views"]} v @param {string} harness @param {string} what */
export const can = (v, harness, what) => v.tools?.harnesses.find((one) => one.harness === harness)?.can[what] !== "no";

/** What is drawn or sent of it, flat, for `shallow`; null without one. @param {DeckhandState} s */
export function sessionOf(s) {
  const { views } = s;
  const row = views.sessions?.[shownId(s)];
  if (!row) return null;
  const { session: id, main, project, conversation, folder } = row;
  const machine = views.workspaces?.machines.find((one) => one.machine === machineOfId(id));
  const shown = views.tabs?.[main]?.shows;
  const harness = shown?.kind === "agent" ? (views.agents?.[shown.agent]?.harness ?? "") : "";
  return {
    id, main, project, conversation, folder, harness, title: row.title, home: views.atlas?.session === id, files: !main, pinned: row.pinned !== undefined, unsent: row.unsent_comments,
    /** The one with the keyboard. What this window has selected comes before what the session had last. */
    front: (views.desk.session === id && views.desk.tab) || row.active,
    /** Another machine's, by its id, and by its name and state where that is known. */
    remote: machineOfId(id), machine: machine?.name ?? "", state: machine?.state, icon: runsIn(views, row)[0],
    renames: Boolean(conversation) && !machineOfId(id) && can(views, harness, "rename"),
  };
}

/** Whether what a session shows is of before: its machine is not connected. @param {Session} session */
export const isAway = ({ remote, state }) => remote !== "" && state !== "online";

/** @type {Partial<Record<Outcome["result"], string>>} */
const ENDS = { done: "ended", failed: "failed", stopped: "was stopped", lost: "is gone, and nobody saw how it ended" };
/** Why a program is gone, in a sentence. @param {string} name @param {Outcome} outcome */
const endOf = (name, outcome) => `${name} ${ENDS[outcome.result]}${outcome.result === "failed" && outcome.message ? `: ${outcome.message}` : ""}`;

/** @param {DeckhandState["views"]} v @param {TabRow} row */
function factsOf(v, row) {
  const { tab: id, title, mark, unseen, preview, pinned, shows, opened_by_plugin: plugin = "" } = row;
  const agent = shows.kind === "agent" ? shows.agent : undefined;
  /** @type {AgentRow | undefined} */
  const runs = agent ? v.agents?.[agent] : undefined;
  const now = runs?.activity;
  const doc = shows.kind === "doc" ? v.docs?.[shows.doc] : undefined;
  const harness = runs?.harness ?? "";
  const failed = now?.state === "exited" && now.outcome.result === "failed" ? now.outcome : undefined;
  return {
    id, title, mark, unseen, preview, pinned, plugin, shows, agent, harness, state: now?.state,
    name: harness && harnessName(v, harness), model: runs?.model ?? "", muted: runs?.muted === true,
    ended: now?.state === "exited" ? endOf(harnessName(v, harness), now.outcome) : "",
    /** Another model may help one that failed, but not where its program isn't there at all. */
    picks_model: failed !== undefined && failed.code !== "not_installed" && can(v, harness, "model"),
    takes: harness === "" || can(v, harness, "prompt"),
    dirty: doc !== undefined && doc.saved !== doc.rev,
  };
}

/** Its tabs, without Atlas's own pages: those are in Atlas's bar. For `sameRows`. @param {DeckhandState} s @returns {Tab[]} */
export function tabsOf(s) {
  const { views } = s;
  return (views.sessions?.[shownId(s)]?.tabs ?? NONE).map((id) => views.tabs?.[id]).filter((row) => row && row.shows.kind !== "atlas").map((row) => factsOf(views, row));
}

/** @param {PaneLayout | undefined} layout */
const leavesOf = (layout) => (layout?.nodes ?? NONE).flatMap((node) => (node.kind === "pane" ? [node] : []));

/**
 * Whether the panes for files and changes are on screen, which are a session's own set: those that the tab in front is in
 * (`SessionPanes`). Of a folder without an agent there are only these.
 * @param {DeckhandState} s
 */
export function inFiles(s) {
  const session = sessionOf(s);
  return Boolean(session) && (session.files || leavesOf(s.views.panes?.[session.id]?.files).some(({ tabs }) => tabs.includes(session.front)));
}

/** What the open drawer is beside. A full work page can cover the IDE without changing its panes. @param {DeckhandState} s */
export function ideHostOf(s) {
  const { ui, views: { navigation, desk, atlas } } = s;
  if (ui.ide_open !== true || !desk) return null;
  // Jobs and Mods open before their left tab arrives. Closing over Files would make overlays.sync
  // send a second tab change back to Sessions, undoing the request.
  if (desk.left_tab === "files" && ((ui.jobs_open && ui.jobs_pending) || (ui.plugins_open && ui.plugins_pending))) return "ide";
  if (desk.atlas_open || atlas?.open || ui.atlas_open || ui.jobs_open || ui.plugins_open ||
      ["jobs", "all_jobs", "plugins", "services"].includes(desk.left_tab) ||
      ["atlas", "jobs", "services"].includes(navigation?.focus?.split(":")[0])) return "page";
  // Opening a folder selects Files before it has a session or a first editor tab.
  if (desk.left_tab === "files" && !shownId(s)) return "ide";
  return inFiles(s) ? "ide" : shownId(s);
}

/** The panes on screen, as the core has them. @param {DeckhandState} s @returns {PaneLayout | null} */
export const treeOf = (s) => s.views.panes?.[shownId(s)]?.[inFiles(s) ? "files" : "main"] ?? null;
/** The tab in front of one of the two sets of panes, on screen or not. @param {DeckhandState} s @param {"main" | "files"} set */
export function frontOf(s, set) {
  const layout = s.views.panes?.[shownId(s)]?.[set];
  return leavesOf(layout).find(({ pane }) => pane === layout.focused)?.active;
}

/** @param {PaneLayout | null} tree @param {Tab[]} tabs @param {TabId | undefined} front @returns {Pane[]} */
export function panesOf(tree, tabs, front) {
  const first = (own, active) => (own.some((tab) => tab.id === active) ? active : (own[0]?.id ?? ""));
  if (!tree) return tabs.length > 0 ? [{ id: "", active: first(tabs, front), tabs }] : [];
  return leavesOf(tree).map(({ pane, tabs: ids, active }) => {
    const own = ids.map((id) => tabs.find((tab) => tab.id === id)).filter(Boolean);
    return { id: pane, active: first(own, active), tabs: own }; // (the one in front may be a page of Atlas's)
  });
}

// ---- where the panes are ----

/** A node with its place in the whole: `[x, y, width, height]`, each from 0 to 1. @typedef {{ pane?: PaneId, split?: SplitId, side_by_side?: boolean, per_mille?: number, box: number[], sides: Placed[] }} Placed */

/** The core's list as the tree it is: each node names the split it is in, and of the two in one the first comes first. @param {PaneLayout} layout @returns {Placed} */
export function nest({ nodes }) {
  const splits = new Map();
  let root;
  for (const node of nodes) {
    const over = splits.get(node.within);
    const one = { ...node, box: over ? half(over) : [0, 0, 1, 1], sides: [] };
    if (one.kind === "split") splits.set(one.split, one);
    if (over) over.sides.push(one);
    else root = one;
  }
  return root;
}
/** The place of the next one in a split. */
function half({ side_by_side, per_mille, box: [x, y, w, h], sides }) {
  const share = per_mille / 1000;
  const [from, long] = sides.length > 0 ? [share, 1 - share] : [0, share];
  return side_by_side ? [x + w * from, y, w * long, h] : [x, y + h * from, w, h * long];
}
const flat = (/** @type {Placed} */ node) => (node.pane ? [node] : node.sides.flatMap(flat));

/** The pane right behind the edge on that side; of several there, the one beside this one's middle (`Tree::step` of the core). @param {PaneLayout} layout @param {PaneId} pane @param {Side} side @returns {PaneId | undefined} */
export function paneBeside(layout, pane, side) {
  const all = flat(nest(layout));
  const own = all.find((one) => one.pane === pane)?.box;
  if (!own) return undefined;
  const [along, across] = side === "left" || side === "right" ? [0, 1] : [1, 0];
  const ahead = side === "right" || side === "down";
  const ends = (box, axis) => box[axis] + box[axis + 2];
  const middle = own[across] + own[across + 2] / 2;
  const near = (a, b) => Math.abs(a - b) < 1e-9;
  return all.find(({ box }) => (ahead ? near(box[along], ends(own, along)) : near(ends(box, along), own[along])) && box[across] < middle && ends(box, across) > middle - 1e-9)?.pane;
}

// ---- how a tab looks ----

const KIND_ICONS = { shell: "terminal", changes: "replace", browser: "browser", app: "app-tab", agent: "bot" };
const DOC_ICONS = { editor: "file", page: "book-open", image: "eye", diff: "replace" };
const KIND_NAMES = { shell: "Shell", changes: "Changes", browser: "Browser", app: "App", doc: "File", agent: "Agent" };
/** What a mod adds. */
export const MOD_ICON = "layout-dashboard";

/** @param {Pick<Tab, "shows" | "harness">} tab */
export const iconOf = ({ shows, harness }) => (harness ? harnessIcon(harness) : shows.kind === "doc" ? DOC_ICONS[shows.view] : KIND_ICONS[shows.kind]) ?? "file";
/** @param {Tab} tab */
export const titleOf = ({ title, name, shows }) => title || name || KIND_NAMES[shows.kind] || "Tab";

/** @type {{ [kind: string]: import("deckhand").SurfaceKind }} */
const SURFACES = { agent: "terminal", shell: "terminal", changes: "diff", browser: "browser", app: "app" };
/** @type {Record<DocTab["view"], import("deckhand").SurfaceKind>} */
const DOCS = { editor: "editor", page: "markdown", image: "image", diff: "diff" };
/** The surface that shows a tab; null for a kind that only a newer core has. @param {Pick<Tab, "shows">} tab */
export const surfaceKindOf = ({ shows }) => (shows.kind === "doc" ? DOCS[shows.view] : SURFACES[shows.kind]) ?? null;

/** @typedef {{ icon: string, ink: "warning" | "danger" | "info", text: string }} Marked */
/** What a tab wants of the user, as the core has it in one word. @type {Partial<Record<TabRow["mark"], Marked>>} */
const MARKS = {
  waiting: { icon: "circle-alert", ink: "warning", text: "waiting for you" },
  error: { icon: "triangle-alert", ink: "danger", text: "stopped with an error" },
  question: { icon: "info", ink: "warning", text: "asked a question" },
  unseen: { icon: "bell", ink: "info", text: "unread" },
};
/** @param {Pick<Tab, "mark" | "unseen">} tab @returns {Marked | null} */
export const markOf = ({ mark, unseen }) => MARKS[mark] ?? (unseen ? MARKS.unseen : null);

/** Whether the program of a tab is gone, or not there yet. @param {Tab} tab */
export const isEnded = ({ shows, state }) => state === "exited" || state === "not_started" || (shows.kind === "shell" && shows.state === "exited");

/** Everything its strip shows of a tab, for a screen reader. @param {Tab} tab */
export const describe = (tab) =>
  [
    titleOf(tab), tab.dirty && "unsaved changes", tab.preview && "preview", tab.pinned && "pinned", isEnded(tab) && (tab.state === "not_started" ? "not started" : "exited"), markOf(tab)?.text, tab.muted && "peer messages muted",
    tab.plugin && `opened by mod ${tab.plugin}`,
  ].filter(Boolean).join(", ");

/** What the pointer on a tab says: why it ended, its agent's model, else its whole name, which the strip cuts off. @param {Tab} tab */
export const tipOf = (tab) => [tab.ended || (tab.model ? `${tab.name} · model ${tab.model}` : titleOf(tab)), tab.plugin && `Opened by mod ${tab.plugin}`].filter(Boolean).join(" · ");

/** The panes of the running mods that are made to be a tab. For `sameRows`. @param {DeckhandState} s */
export const modPanesOf = (s) =>
  Object.values(s.views.plugins ?? {}).flatMap(({ about }) =>
    (about.state === "running" ? (about.adds?.panes ?? NONE) : NONE).filter(({ kind, placement }) => kind === "panel" && placement === "tab").map(({ id, title }) => ({ mod: about.plugin, pane: id, title: title || id })),
  );

// ---- where the session is ----

/**
 * Its project's name and whether that is a Dry Dock, its checkout's branch, and where it is when that is not plain: another machine, and
 * how its panes are split. For `shallow`.
 * @param {DeckhandState} s
 */
export function placeOf(s) {
  const { projects, file_tree: files } = s.views;
  const session = sessionOf(s);
  const project = projects?.[session?.project];
  const folder = session?.folder ?? project?.folder;
  // (`checkouts` are those of whatever repository this window looks at)
  const checkout = files?.checkouts.find((one) => one.path === folder);
  const tree = treeOf(s);
  const panes = leavesOf(tree).length;
  return {
    project: project?.name ?? (!session || session.home ? "" : session.files ? nameIn(session.folder ?? "") : "Chats"),
    branch: checkout?.git ? checkout.git.branch || "Detached HEAD" : ((!session?.folder || session.folder === project?.folder) && project?.branch) || "",
    worktree: checkout ? !checkout.main : false,
    chat: Boolean(session) && !session.project && !session.files,
    dock: Boolean(project?.dock),
    at: [session?.remote && (session.machine || "Another machine"), tree?.zoomed ? "Zoomed" : panes > 1 && `${panes} panes`].filter(Boolean).join(" · "),
  };
}

/** The buttons of the project's other pages, with how much is in each. For `shallow`. @param {DeckhandState} s */
export function modesOf(s) {
  const { jobs, tools } = s.views;
  const project = sessionOf(s)?.project;
  const own = (rows) => (project ? (rows ?? NONE).filter((one) => one.project === project).length : 0);
  const label = (name, count) => (count > 0 ? `${name} ${count}` : name);
  return [label("Jobs", own(jobs?.jobs)), label("Tools", own(tools?.tools))];
}

/** Where its project's name leads: the other sessions of the project, and the last one of each other project. @param {DeckhandState} s */
export function placesOf(s) {
  const { views } = s;
  const session = sessionOf(s);
  const open = byUse(Object.values(views.sessions ?? {}).filter((one) => !isAtlas(views, one)));
  const own = open.filter((one) => one.project === session?.project);
  const others = [...new Map(open.filter((one) => one.project !== session?.project).toReversed().map((one) => [one.project, one])).values()].toReversed(); // the last used of each
  return [
    ...own.map((one) => ({ id: one.session, label: sessionTitle(one), section: "Sessions of this project", detail: one.session === session?.id ? "on screen" : "" })),
    ...others.map((one) => ({ id: one.session, label: views.projects?.[one.project]?.name ?? "Chats", section: "Other projects", detail: one.title })),
  ];
}

// ---- the deck ----

/** Which of the groups of the deck a session is in. @type {Partial<Record<SessionRow["mark"], string>>} */
const GROUP = { waiting: "needs", error: "needs", question: "needs", unseen: "needs", working: "working" };

/** What a card says of each open session, flat; nothing while one is on screen. @param {DeckhandState} s */
export function deckOf(s) {
  const { views } = s;
  if (sessionOf(s)) return NONE;
  return byUse(Object.values(views.sessions ?? {}).filter((one) => !isAtlas(views, one))).map((one) => {
    const machine = views.workspaces?.machines.find(({ machine }) => machine === machineOfId(one.session));
    const reached = !machineOfId(one.session) || machine?.state === "online";
    const [tone, status] = one.missing ? /** @type {const} */ (["danger", "Missing"]) : statusOf(one, reached);
    return {
      id: one.session, title: sessionTitle(one), icon: runsIn(views, one)[0], tone, status, unread: one.unseen, pinned: one.pinned !== undefined,
      place: [views.projects?.[one.project]?.name ?? (one.main ? "Chats" : "Files"), machine?.name].filter(Boolean).join(" · "),
      group: GROUP[one.mark] ?? (one.unseen ? "needs" : "other"),
    };
  });
}

// ---- what can be done with a tab ----

/** @typedef {{ id: string, label: string, section: string, disabled: boolean, detail?: string, ui?: Record<string, unknown>, commands: PanelCommand[] }} Action */

const SIDES = /** @type {const} */ ({ left: "on the left", right: "on the right", up: "above", down: "below" });

/** Whether a session's panes and tabs can be moved: Atlas's have one place each, and another machine's are laid out there. @param {Session} session */
export const canArrange = ({ home, remote }) => !home && !remote;

/** Whether a tab closes on its own and moves in its strip: `main` closes with its session, and stays first. @param {Tab} tab @param {TabId | undefined} main */
export const isLoose = (tab, main) => !tab.pinned && tab.id !== main;

/** How the agent of a tab starts again; null while it isn't known, as it starts then. The core asks first while it works. @param {Tab} tab @returns {{ label: string, command: PanelCommand } | null} */
export function restartOf({ agent, state }) {
  if (!agent || !state) return null;
  if (state === "exited" || state === "not_started") return { label: "Resume session", command: { type: "agent.resume", what: { kind: "agent", agent } } };
  const works = state === "working" || state === "waiting_on_background";
  return { label: works ? "Stop and restart" : "Restart session", command: { type: "agent.restart", which: { kind: "one", agent } } };
}

/** The same with another model, for one that failed. @param {Tab} tab @returns {PanelCommand} */
export const withModel = ({ agent }) => ({ type: "agent.resume", what: { kind: "agent", agent }, pick_model: true });

/** What a split of `pane` sends, with `tab` in the new pane, or with none a new shell; null when nothing can go there. @param {Pane | undefined} pane @param {boolean} files @param {"right" | "down"} direction @param {Tab} [tab] @returns {PanelCommand | null} */
export function splitOf(pane, files, direction, tab) {
  const alone = !(pane?.tabs.length > 1);
  // a pane's only tab stays, and a shell is no neighbour of a file
  if (!pane?.id || ((alone || !tab) && files)) return null;
  return { type: "pane.split", pane: pane.id, direction, content: !alone && tab ? { move: tab.id } : { shell: {} } };
}

/** Why the core would take no message for a tab now; "" when it would. `null`: there is no agent in it. @param {Session} session @param {Tab} tab */
export function refusalOf(session, tab) {
  if (!tab.agent) return null;
  if (!tab.takes) return `${tab.name} takes none`;
  if (isAway(session)) return "Its machine is offline";
  return isEnded(tab) ? "Its agent is not running" : "";
}

/**
 * The menu of a tab in `pane`: each entry with the commands it sends, one after the other. What writes a message is the
 * window's own, and is in `ui`.
 * @param {Session} session @param {PaneLayout | null} tree @param {Pane} pane @param {Tab} tab @param {boolean} files @returns {Action[]}
 */
export function tabActionsOf(session, tree, pane, tab, files) {
  const { main } = session;
  const at = pane.tabs.indexOf(tab);
  const loose = (/** @type {Tab | undefined} */ one) => Boolean(one) && isLoose(one, main);
  const others = pane.tabs.filter((one) => one !== tab && loose(one));
  /** @param {string} section @param {string} id @param {string} label @param {boolean} enabled @param {PanelCommand[]} commands @returns {Action} */
  const entry = (section, id, label, enabled, ...commands) => ({ id, label, section, disabled: !enabled, commands });
  const split = (id, label, /** @type {"right" | "down"} */ direction) => {
    const command = splitOf(pane, files, direction, tab);
    return entry("Pane", id, label, command !== null, ...(command ? [command] : []));
  };
  const to = (/** @type {PaneId | undefined} */ id, index = undefined) => /** @type {const} */ ({ type: "tab.move", tab: tab.id, pane: id, ...(index !== undefined && { index }) });
  const panes = leavesOf(tree).map((one) => one.pane);
  const next = panes.length > 1 ? panes[(panes.indexOf(/** @type {PaneId} */ (pane.id)) + 1) % panes.length] : undefined;
  const beside = panes.length > 2 ? Object.keys(SIDES).map((side) => /** @type {const} */ ([side, paneBeside(tree, /** @type {PaneId} */ (pane.id), /** @type {Side} */ (side))])).filter(([, id]) => id) : [];
  const [restart, refused] = [restartOf(tab), refusalOf(session, tab)];
  const own = /** @type {PaneId} */ (pane.id);
  return [
    ...(canArrange(session)
      ? [
          split("split-right", "Split right", "right"),
          split("split-down", "Split down", "down"),
          entry("Move", "move-next", "Move to next pane", next !== undefined, to(next)),
          ...beside.map(([side, id]) => entry("Move", `pane-${side}`, `Move to the pane ${SIDES[side]}`, true, to(id))),
          entry("Move", "move-left", "Move left", Boolean(own) && loose(tab) && loose(pane.tabs[at - 1]), to(own, at - 1)),
          entry("Move", "move-right", "Move right", Boolean(own) && loose(tab) && at < pane.tabs.length - 1, to(own, at + 1)),
        ]
      : []),
    ...(refused !== null ? [{ ...entry("Tab", "message", "Message…", refused === ""), detail: refused, ui: { message_open: true, message_to: { tab: tab.id } } }] : []),
    ...(tab.preview ? [entry("Tab", "keep", "Keep open", true, { type: "tab.keep", tab: tab.id })] : []),
    ...(tab.agent && tab.state && tab.takes ? [entry("Tab", "mute", tab.muted ? "Unmute peer messages" : "Mute peer messages", true, { type: "agent.mute", agent: tab.agent, muted: !tab.muted })] : []),
    ...(restart ? [entry("Tab", "restart", restart.label, true, restart.command)] : []),
    // the main tab closes with its session alone
    ...(tab.id === main && !session.home ? [entry("Close", "close-session", "Close session", true, { type: "session.close", session: session.id })] : [entry("Close", "close", "Close tab", loose(tab), { type: "tab.close", tab: tab.id })]),
    entry("Close", "close-others", "Close other tabs", others.length > 0, ...others.map((one) => /** @type {const} */ ({ type: "tab.close", tab: one.id }))),
  ];
}

// A tab that is dragged is a path to the window, the only thing its elements carry: `/deckhand-tab/tab_71/zsh`,
// whose last part is what is seen under the pointer.
const DRAGGED = /^\/deckhand-tab\/(tab_[^/]+)\//;

/** @param {Tab} tab */
export const dragOf = (tab) => [`/deckhand-tab/${tab.id}/${titleOf(tab).replaceAll("/", "∕")}`];

/** The id of the tab that was dropped; "" for a file. @param {string[]} paths */
export const droppedOf = (paths) => DRAGGED.exec(paths[0] ?? "")?.[1] ?? "";

// ---- what changed for the harnesses ----

/** What changed, in the words of its bar. @type {Record<import("../../lib/protocol.gen.js").OfferKind, (name: string, offer: import("../../lib/protocol.gen.js").HarnessOffer) => string>} */
const CHANGED = {
  files: (name, { files }) => `${files ? plural(files.count, "file") : "Files"} that ${name} reads changed.`,
  version: (name, { version }) => `${name} ${version ? `${version} ` : ""}is installed, and older ones run.`,
  integration: (name) => `Deckhand's own part for ${name} changed.`,
  extensions: (name) => `The extensions of ${name} changed.`,
  tools: (name) => `The tools of ${name} changed.`,
};
/** How far one is with it. @type {Record<import("../../lib/protocol.gen.js").NeedState, (does: string) => string>} */
const STEPS = { open: (does) => does, queued: (does) => `${does} once it is idle`, doing: (does) => `${does} now`, by_hand: (does) => `${does} only by hand: Deckhand can't` };
/** What it takes, in a word for the one row and for a button. @param {boolean} restart */
const takes = (restart) => (restart ? "restarts" : "reloads");
/** @param {import("../../lib/protocol.gen.js").AgentNeed} need */
export const stepOf = ({ restart, state }) => STEPS[state](takes(restart));

/**
 * What changed since agents started that still run, and which of them need it: of each kind one, unless the user put it off. What
 * needs nobody is not said. `reload` and `restart`: how many are to be asked for each. Flat, for `sameRows`.
 * @param {DeckhandState} s
 */
export function offersOf(s) {
  const { status, tabs, agents, sessions } = s.views;
  return (status?.offers ?? NONE).filter((one) => !one.later).flatMap((one) => {
    const those = Object.values(tabs ?? {}).flatMap((tab) => (tab.shows.kind === "agent" && agents?.[tab.shows.agent]?.harness === one.harness ? (tab.shows.needs ?? NONE).filter((need) => need.offer === one.offer).map((need) => ({ tab, need })) : []));
    if (those.length === 0) return [];
    const open = (restart) => those.filter(({ need }) => need.state === "open" && need.restart === restart).length;
    return [{
      key: `${one.harness}-${one.offer}`, harness: one.harness, offer: one.offer, message: CHANGED[one.offer](harnessName(s.views, one.harness), one), reload: open(false), restart: open(true),
      only: those.length === 1 ? those[0].tab.tab : "",
      details: [...(one.files?.names ?? NONE), ...those.map(({ tab, need }) => `${sessions?.[tab.session]?.title || tab.title}: ${stepOf(need)}`)].join("\n"),
    }];
  });
}
/** What the user put off: `<harness>-<offer>` of each, in one string. @param {DeckhandState} s */
export const putOffOf = (s) => (s.views.status?.offers ?? NONE).filter((one) => one.later).map((one) => `${one.harness}-${one.offer}`).join(" ");
