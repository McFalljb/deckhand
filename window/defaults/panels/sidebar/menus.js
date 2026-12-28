// What the sidebar's menus offer: of a session, a project, a folder, a machine, and of the Bridge itself.
// Each is a list for `Sidebar.openMenu`. An action the core does not allow here is shown, and is off.

import { setUi, store, toast } from "deckhand";
import { HARNESSES, defaultHarness, isTab, launch } from "../overlays/model.js";
import { messageTo, sessionRefusal } from "../modals/agents.js";
import { browse, placement, send, startIn } from "./act.js";
import { FILTERS, NO_FILTER, SORTS, harness, machineCommand, pageOf, reasonOf, savedId, titleOf } from "./model.js";

/**
 * An entry of a menu: `[id, label, what it does, more]`.
 * @typedef {{ detail?: string, shortcut?: string, off?: boolean }} More
 * @typedef {[string, string, (cx: any) => void, More?]} Entry
 */

/** Entries under one heading. What is not one (`false`) is left out. @param {(Entry | any)[]} entries */
export const under = (section, entries) =>
  entries.filter(Boolean).map(([id, label, does, { detail = "", shortcut = "", off = false } = {}]) => ({
    does,
    item: { id, label, section, ...(detail && { detail }), ...(shortcut && { shortcut }), ...(off && { disabled: true }) },
  }));

const copied = async (request) => {
  if ((await send(request)).ok) toast("Copied", "success");
};

export const pin = (id, pinned, index) => void send({ type: "set_pinned", ...id, pinned, ...(index === undefined ? {} : { index }) });
/** Takes a session or a project out of the lists, or back; nothing is deleted. */
export const hideRow = (id, hidden) => void send({ type: "set_hidden", ...id, hidden });
const hide = (id, hidden) => ["hide", hidden ? "Show" : "Hide", () => hideRow(id, !hidden)];

const renamed = (s, make) => ({ title: "Rename session", label: "Session name", submit: "Rename", value: titleOf(s), make });
/** What asks for another name of an open session; `null`: what runs in it takes none. */
export const renameOpen = (s) =>
  s.pi_session_id && !s.machine && (s.agent === "claude" || s.pi_rename)
    ? renamed(s, (name) => (s.pi_rename ? { type: "pi_rename", pi_session_id: s.pi_session_id, name } : { type: "claude_rename", claude_session_id: s.pi_session_id, title: name }))
    : null;
/** The same of a saved one: only the core's own records have a name to change. */
export const renameSaved = (s) => (s.record ? renamed(s, (name) => ({ type: "claude_rename", claude_session_id: savedId(s), title: name })) : null);

/** Marks an open session as seen in all its tabs, or the tab it shows as not seen. */
export const markUnread = (s, unread) =>
  void send(s.pi_session_id && !unread ? { type: "set_unread", pi_session_id: s.pi_session_id, unread } : { type: "set_unread", tab_id: s.active_tab, unread });

/** The Chats folder, where a chat outside of the projects is. */
const chatsFolder = () => (store.getState().workspaces.items ?? []).find((one) => one.group === "chats" && !one.machine && !one.missing);

/**
 * The agents that can start in a project, or in the Chats folder: the id, the name, the icon and the command of
 * each. On another machine those it does not say it lacks; a core starts no Copilot there.
 * @returns {[string, string, string, any][]}
 */
export function starts(project) {
  const state = store.getState();
  const agents = HARNESSES.filter(([id]) => !isTab(id));
  if (project.machine) {
    const there = (state.workspaces.machines ?? []).find((one) => one.no === project.machine)?.harnesses ?? {};
    return agents
      .filter(([id]) => id !== "copilot" && there[id] !== false)
      .map(([id, name, icon]) => [id, name, icon, { type: id === "pi" ? "new_chat" : "new_claude_session", ...placement(project), ...(id !== "pi" && id !== "claude" && { harness: id }) }]);
  }
  const here = new Set((state.settings.harnesses ?? []).filter((one) => one.installed).map((one) => one.id));
  return agents.filter(([id]) => here.has(id)).map(([id, name, icon]) => [id, name, icon, launch(state, project.id, id, "")]);
}

/** The agents a chat can start with. */
export const chatStarts = () => {
  const folder = chatsFolder();
  return folder ? starts(folder) : [];
};

/** Starts a chat with the agent that was used last. */
export function newChat() {
  const folder = chatsFolder();
  const state = store.getState();
  const request = folder && launch(state, folder.id, defaultHarness(/** @type {any} */ (state.settings)), "");
  if (request) send(/** @type {any} */ (request));
  else toast(folder ? "No agent is installed for a chat" : "The Chats folder is not available", "danger");
}

/** Starts a session on the project that is selected: with the form, or on the project's own machine. */
export function newSession() {
  const { items, selected } = store.getState().workspaces;
  const project = (items ?? []).find((one) => one.id === selected);
  if (project?.machine) return startIn(project);
  setUi({ new_menu_open: true });
}

/** What is new. A chat starts with the agent that was used last, or with the one that is chosen. */
export const newMenu = (view, { may }) => [
  ...under("New", [
    ["session", "New session…", () => void newSession(), { shortcut: "shift-cmd-n" }],
    ["chat", "New chat", newChat, { detail: "Outside your projects", off: !may("new_chat") || !chatsFolder() }],
    ["dock", "New Dry Dock", () => setUi({ dry_dock_open: true }), { detail: "Folders from several places" }],
    ["project", "Add project…", (cx) => view.addProject(cx), { off: !may("add_project") }],
    ["folder", "Open folder…", (cx) => view.openFolder(cx), { detail: "In the IDE, without adding it" }],
  ]),
  ...under("New chat with", chatStarts().map(([id, name, , request]) => [`chat-${id}`, name, () => void send(request), { off: !may("new_chat") }])),
];

const ticked = (is) => (is ? { detail: "✓" } : {});
const sorts = (by, choose) => under("Sort by", SORTS[0].map((value, i) => [`sort-${value}`, SORTS[1][i], (cx) => choose(value, cx), ticked(value === by)]));

/** The filter of "Sessions": the core's own, which it keeps. */
export function sessionsFilter(view, { sessions, hidden, grouped }) {
  const attention = sessions.view === "attention";
  const only = (id, label, is) => [id, label, () => void send({ type: "set_filter", [id]: !is }), ticked(is)];
  return [
    ...under("Show sessions", [
      ["all", "All", () => view.showAll(), ticked(!attention && !sessions.only_running && !sessions.only_waiting && !sessions.only_pinned)],
      ["attention", "By what needs you", () => void send({ type: "set_sidebar_view", view: attention ? "projects" : "attention" }), ticked(attention)],
      only("running", "Running", !!sessions.only_running),
      only("waiting", "Waiting", !!sessions.only_waiting),
      only("pinned", "Pinned", !!sessions.only_pinned),
      ["hidden", "Hidden too", () => void send({ type: "set_filter", show_hidden: !hidden }), ticked(hidden)],
    ]),
    ...sorts(sessions.sort ?? "recent", (by) => void send({ type: "set_sort", section: "sessions", by })),
    ...under("List", [
      ["grouped", "Group by project", (cx) => view.set(cx, { grouped: !grouped }), ticked(grouped)],
      ["dense", "Compact rows", (cx) => view.set(cx, { dense: !view.dense }), ticked(view.dense)],
    ]),
  ];
}

/** The filter of "Chats" or of "Dry Docks", which is the sidebar's: `filter` as it is, `change` with what is new of it. */
export function kindFilter(title, filter, change) {
  const only = (id, label) => [id, label, (cx) => change(cx, { [id]: !filter[id] }), ticked(filter[id])];
  return [
    ...under(`Show ${title.toLowerCase()}`, [
      ["all", "All", (cx) => change(cx, NO_FILTER), ticked(!FILTERS.some(([id]) => filter[id]))],
      ...FILTERS.map(([id, label]) => only(id, label)),
      only("hidden", "Hidden too"),
    ]),
    ...sorts(filter.sort, (sort, cx) => change(cx, { sort })),
  ];
}

/** The filter of the projects. */
export const projectsFilter = ({ hidden }, by) => [
  ...under("Show projects", [["hidden", "Hidden too", () => void send({ type: "set_filter", show_hidden: !hidden }), ticked(hidden)]]),
  ...sorts(by, (to) => void send({ type: "set_sort", section: "projects", by: to })),
];

// ---- sessions ----

/** The places a conversation can go on: of an open session, or of a saved pi one. */
const handoffs = (targets, file, may) =>
  targets.map(({ id, run, folder, label }) => [`continue-${id}`, `Continue on ${label}`, () => void send({ type: "pi_handoff", ...file, to_project_id: id, run, folder }), { off: !may("pi_handoff") }]);

export function sessionMenu(view, { places, may, online }, s) {
  const [title, sid] = [titleOf(s), s.pi_session_id];
  const file = { project_id: s.project, pi_session_id: sid };
  const known = sid && s.project && !s.machine;
  const onDisk = known && (s.agent !== "claude" || s.transcript);
  const moves = s.pinned && s.pin_index !== undefined ? [["up", "Move up", s.pin_index - 1], ["down", "Move down", s.pin_index + 1]] : [];
  const rename = renameOpen(s);
  const refused = sessionRefusal(store.getState(), s.id); // null: it has no agent
  return [
    ...under(title, [
      ["why", reasonOf(s, online(s)), () => {}, { off: true }],
      ["info", "Session info…", (cx) => view.showInfo(cx, file), { off: !known || !may("session_info") }],
      refused !== null && ["message", "Message…", () => setUi(messageTo({ session: s.id })), { off: refused !== "", detail: refused }],
      rename && ["rename", "Rename…", (cx) => view.ask(cx, rename)],
      ["pin", s.pinned ? "Unpin" : "Pin", () => pin({ pi_session_id: sid }, !s.pinned), { off: !sid, detail: sid ? "" : "Not saved yet" }],
      ...moves.filter(([, , to]) => to >= 0 && to < (s.pin_count ?? Infinity)).map(([id, label, to]) => [id, label, () => pin({ pi_session_id: sid }, true, to)]),
      s.active_tab > 0 && (s.unseen ? ["read", "Mark as read", () => markUnread(s, false)] : ["unread", "Mark as unread", () => markUnread(s, true)]),
      // above the places it can go on: with other machines there are many, and what is under them is out of sight
      ["restart", "Restart session", () => void send({ type: "restart_session", session: s.id })],
      ["close", "Close session", () => void send({ type: "close_session", session: s.id }), { detail: places.get(s.project)?.name ?? "" }],
    ]),
    ...under("More", [
      ["focus", "Focus", () => view.focusSession(s)],
      onDisk && ["reveal", "Reveal in Finder", () => void send({ type: "reveal", ...file }), { off: !may("reveal") }],
      onDisk && ["path", "Copy path", () => void copied({ type: "copy_path", ...file }), { off: !may("copy_path") }],
      sid && hide({ pi_session_id: sid }, s.hidden),
    ]),
    ...under("Go on elsewhere", [
      s.id === view.sessions.value.current && ["handoff", "Hand off…", () => setUi({ handoff_open: true }), { detail: "To another agent, with a note" }],
      ...handoffs((s.handoff ?? []).filter((to) => to.to_project_id > 0).map((to) => ({ ...to, id: to.to_project_id })), file, may),
    ]),
  ];
}

export function savedMenu(view, { places, may }, s) {
  const [title, sid] = [titleOf(s), savedId(s)];
  const file = { project_id: s.project_id, pi_session_id: sid };
  const rename = renameSaved(s);
  const targets = s.harness === "pi" && !s.gone ? (places.get(s.project_id)?.project.targets ?? []) : [];
  return [
    ...under(title, [
      ["resume", "Resume", () => void send({ type: "open_session", ...file }), { detail: s.gone ? "Its file is gone" : harness(s)[1], off: !!s.gone }],
      ["info", "Session info…", (cx) => view.showInfo(cx, file), { off: !!s.gone || !may("session_info") }],
      ["pin", s.pinned ? "Unpin" : "Pin", () => pin({ pi_session_id: sid }, !s.pinned)],
      rename && ["rename", "Rename…", (cx) => view.ask(cx, rename)],
      !s.gone && ["reveal", "Reveal in Finder", () => void send({ type: "reveal", ...file }), { off: !may("reveal") }],
      !s.gone && ["path", "Copy path", () => void copied({ type: "copy_path", ...file }), { off: !may("copy_path") }],
      hide({ pi_session_id: sid }, s.hidden),
    ]),
    ...under("Go on elsewhere", handoffs(targets.filter((to) => to.can_continue).map((to) => ({ ...to, id: to.project_id, label: to.label.replace(/^New session (on )?/, "") })), file, may)),
  ];
}

// ---- projects and folders ----

/** What asks for another name of a project. */
export const renameProject = (project) => ({
  title: "Rename project", label: "Project name", submit: "Rename", value: project.name ?? "", blank: true,
  help: "Leave it empty to use the folder's name.", make: (name) => ({ type: "rename_project", project_id: project.id, name }),
});

/** What asks for a folder to work in. */
export const newProject = (folders) => ({
  title: "Add project", label: "Folder", submit: "Add project", folder: true,
  offers: (folders ?? []).filter((folder) => folder.path && !folder.missing), make: (cwd) => ({ type: "add_project", cwd }),
});

export function projectMenu(view, { may, reachable }, project, name) {
  const target = { project_id: project.id };
  const off = !reachable(project);
  return [
    ...under(name, [
      ["start", "New session…", () => void startIn(project), { off }],
      ...starts(project).map(([id, agent, , request]) => [id, `New ${agent} session`, () => void send(request), { off: off || !may("new_chat") }]),
      !project.machine && ["files", "Browse files", (cx) => {
        view.selectProject(cx, project);
        browse(project.cwd);
      }],
      ["pin", project.pinned ? "Unpin" : "Pin", () => pin(target, !project.pinned)],
      ["rename", "Rename…", (cx) => view.ask(cx, renameProject(project))],
      !project.machine && ["reveal", "Reveal in Finder", () => void send({ type: "reveal", ...target }), { off: !may("reveal") }],
      !project.machine && ["path", "Copy path", () => void copied({ type: "copy_path", ...target }), { off: !may("copy_path") }],
    ]),
    ...under("List", [
      project.missing
        ? ["forget", "Forget", () => void send({ type: "projects_forget_missing", cwds: [project.cwd] }), { detail: "Its folder is gone" }]
        : ["hide", project.hidden ? "Show in the list" : "Remove from the list", () => hideRow(target, !project.hidden), { detail: project.hidden ? "" : "Its files stay" }],
    ]),
  ];
}

/** A folder that was opened in the IDE. */
export const folderMenu = (_, { may }, { label, path, missing }) =>
  under(label, [
    ["add", "Add as project", () => void send({ type: "add_project", cwd: path }), { off: !!missing || !may("add_project") }],
    ["reveal", "Reveal in Finder", () => void send({ type: "reveal_in_finder", path }), { off: !!missing }],
    ["forget", "Forget", () => void send({ type: "forget_workspace", path }), { detail: "The folder stays" }],
  ]);

// ---- machines ----

/** What asks for a folder of a machine's. */
export const newFolder = ({ no, name }) => ({ title: `Add folder on ${name}`, label: "Folder", submit: "Add folder", help: "Its full path, or ~/folder.", make: (cwd) => ({ type: "add_project", cwd, machine: no }) });

/** What asks for another name of a machine. */
export const renameMachine = ({ no, name }) => ({ title: `Rename ${name}`, label: "Machine name", submit: "Rename", value: name, make: (text) => ({ type: "machine_rename", no, name: text }) });

/** What asks for a page a machine serves. `then`: what is done once it is open. */
export const machinePage = ({ no, name }, then = () => {}) => ({
  title: `Open web page on ${name}`, label: "Port", submit: "Open page", help: "A port or a port and a path, as 3000/docs.", then,
  make: (text) => {
    const page = pageOf(text);
    return page ? { type: "machine_open_page", no, ...page } : "Enter a port from 1 to 65535, and a path after it if you want one.";
  },
});

export function machineMenu(view, { may }, machine) {
  const { no, name, status } = machine;
  const online = status === "online";
  const act = machineCommand(machine);
  return under(name, [
    act && ["act", machine.action, () => void send(act), { off: !may(act.type) }],
    online && machine.hub_add_project && ["folder", `Add folder on ${name}…`, (cx) => view.ask(cx, newFolder(machine)), { off: !may("add_project") }],
    ["page", "Open web page…", (cx) => view.ask(cx, machinePage(machine)), { off: !online || !may("machine_open_page") }],
    ["rename", "Rename…", (cx) => view.ask(cx, renameMachine(machine)), { off: !may("machine_rename") }],
    ["remove", "Remove…", () => void send({ type: "machine_remove", no }), { off: !may("machine_remove") }],
    ["machines", "All machines…", () => setUi({ machines_open: true })],
  ]);
}
