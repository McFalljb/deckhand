// What the sidebar's menus offer: of a session, a project, a folder, a machine, and of the Bridge itself.
// Each is a list for `Sidebar.openMenu`. An action the core does not allow here is shown, and is off.

import { run, setUi, store, toast } from "deckhand";
import { defaultHarness, launch } from "../overlays/model.js";
import { browse, send, startIn } from "./act.js";
import { SORTS, harness, machineCommand, pageOf, reasonOf, savedId, titleOf } from "./model.js";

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

/** Starts a chat with the agent that was used last. */
export function newChat() {
  const folder = chatsFolder();
  const state = store.getState();
  const request = folder && launch(state, folder.id, defaultHarness(/** @type {any} */ (state.settings)), "");
  if (request) send(/** @type {any} */ (request));
  else toast(folder ? "No agent is installed for a chat" : "The Chats folder is not available", "danger");
}

/** What is new. */
export const newMenu = (view, { may }) =>
  under("New", [
    ["session", "New session…", () => setUi({ new_menu_open: true }), { shortcut: "shift-cmd-n" }],
    ["chat", "New chat", newChat, { detail: "Outside your projects", off: !may("new_chat") || !chatsFolder() }],
    ["dock", "New Dry Dock", () => setUi({ dry_dock_open: true }), { detail: "Folders from several places" }],
    ["project", "Add project…", (cx) => view.addProject(cx), { off: !may("add_project") }],
    ["folder", "Open folder…", (cx) => view.openFolder(cx), { detail: "In the IDE, without adding it" }],
  ]);

/** The Bridge's `⋯`. */
export const bridgeMenu = () =>
  under("Bridge", [
    ["search", "Search project…", () => run("search_project"), { shortcut: "shift-cmd-f" }],
    ["fleet", "Fleet", () => setUi({ fleet_open: true }), { detail: "Every session at once" }],
    ["notifications", "Notifications", () => run("notifications")],
    ["read", "Mark all as read", () => void send({ type: "mark_all_read" }), { shortcut: "alt-shift-cmd-u" }],
    ["usage", "Usage", () => run("usage_page")],
    ["inspect", "Inspect UI", () => run("inspect_ui"), { shortcut: "alt-cmd-u" }],
    ["deck", "Deck view", () => void send({ type: "show_no_session" }), { shortcut: "shift-cmd-\\" }],
  ]);

/** Which sessions are listed, in what order and how. `list` is what is on screen, as `set_sort` names it. */
export function filterMenu(view, { sessions, hidden, machines }, list, by) {
  const attention = sessions.view === "attention";
  const on = (is) => (is ? { detail: "✓" } : {});
  const only = (id, label, is) => [id, label, () => void send({ type: "set_filter", [id]: !is }), on(is)];
  const [values, labels] = SORTS;
  return [
    ...under("Show", [
      ["all", "All", () => view.showAll(), on(!attention && !sessions.only_running && !sessions.only_waiting && !sessions.only_pinned)],
      ["attention", "Needs you", () => void send({ type: "set_sidebar_view", view: attention ? "projects" : "attention" }), on(attention)],
      only("running", "Running", !!sessions.only_running),
      only("waiting", "Waiting", !!sessions.only_waiting),
      only("pinned", "Pinned", !!sessions.only_pinned),
      ["hidden", "Hidden too", () => void send({ type: "set_filter", show_hidden: !hidden }), on(hidden)],
    ]),
    ...under(`Sort ${list}`, values.map((value, i) => [`sort-${value}`, labels[i], () => void send({ type: "set_sort", section: list, by: value }), on(value === by)])),
    ...under("List", [
      // with other machines each of them has its projects
      machines.size === 0 && ["grouped", "Group by project", (cx) => view.set(cx, { grouped: !view.grouped }), on(view.grouped)],
      ["dense", "Compact rows", (cx) => view.set(cx, { dense: !view.dense }), on(view.dense)],
    ]),
  ];
}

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
  return [
    ...under(title, [
      ["why", reasonOf(s, online(s)), () => {}, { off: true }],
      ["info", "Session info…", (cx) => view.showInfo(cx, file), { off: !known || !may("session_info") }],
      ["focus", "Focus", () => view.focusSession(s)],
      ["pin", s.pinned ? "Unpin" : "Pin", () => pin({ pi_session_id: sid }, !s.pinned), { off: !sid, detail: sid ? "" : "Not saved yet" }],
      ...moves.filter(([, , to]) => to >= 0 && to < (s.pin_count ?? Infinity)).map(([id, label, to]) => [id, label, () => pin({ pi_session_id: sid }, true, to)]),
      rename && ["rename", "Rename…", (cx) => view.ask(cx, rename)],
      onDisk && ["reveal", "Reveal in Finder", () => void send({ type: "reveal", ...file }), { off: !may("reveal") }],
      onDisk && ["path", "Copy path", () => void copied({ type: "copy_path", ...file }), { off: !may("copy_path") }],
      sid && hide({ pi_session_id: sid }, s.hidden),
      s.active_tab > 0 && (s.unseen ? ["read", "Mark as read", () => markUnread(s, false)] : ["unread", "Mark as unread", () => markUnread(s, true)]),
    ]),
    ...under("Go on elsewhere", [
      s.id === view.sessions.value.current && ["handoff", "Hand off…", () => setUi({ handoff_open: true }), { detail: "To another agent, with a note" }],
      ...handoffs((s.handoff ?? []).filter((to) => to.to_project_id > 0).map((to) => ({ ...to, id: to.to_project_id })), file, may),
    ]),
    ...under("End", [
      ["restart", "Restart session", () => void send({ type: "restart_session", session: s.id })],
      ["close", "Close session", () => void send({ type: "close_session", session: s.id }), { detail: places.get(s.project)?.name ?? "" }],
    ]),
  ];
}

export function savedMenu(view, { places, may }, s) {
  const [title, sid] = [titleOf(s), savedId(s)];
  const file = { project_id: s.project_id, pi_session_id: sid };
  const rename = renameSaved(s);
  const targets = s.harness === "pi" ? (places.get(s.project_id)?.project.targets ?? []) : [];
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
  title: "Add project", label: "Folder", submit: "Add project", help: "Its full path, or ~/folder.",
  offers: (folders ?? []).filter((folder) => folder.path && !folder.missing), make: (cwd) => ({ type: "add_project", cwd }),
});

/** What binds a session on another machine to its folder as it is listed now. */
export const placement = ({ id, launch_revision }) => ({ project_id: id, ...(launch_revision && { launch_revision }) });

export function projectMenu(view, { may, reachable }, project, name) {
  const target = { project_id: project.id };
  const off = !reachable(project);
  return [
    ...under(name, [
      ["start", "New session…", () => void startIn(project), { off }],
      ["pi", "New pi chat", () => void send({ type: "new_chat", ...placement(project) }), { off: off || !may("new_chat") }],
      ["claude", "New Claude Code session", () => void send({ type: "new_claude_session", ...placement(project) }), { off: off || !may("new_chat") }],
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

export const addFolder = (view, cx, { no, name }) =>
  view.ask(cx, { title: `Add folder on ${name}`, label: "Folder", submit: "Add folder", help: "Its full path, or ~/folder.", make: (cwd) => ({ type: "add_project", cwd, machine: no }) });

export function machineMenu(view, { may }, machine) {
  const { no, name, status } = machine;
  const online = status === "online";
  const settings = ["settings", "Machines settings…", () => run("machines_settings")];
  if (no === 0) return under(name, [["add", "Add a machine…", () => run("machine_add"), { off: !may("machine_add") }], settings]);
  const act = machineCommand(machine);
  return under(name, [
    act && ["act", machine.action, () => void send(act), { off: !may(act.type) }],
    online && machine.hub_add_project && ["folder", `Add folder on ${name}…`, (cx) => addFolder(view, cx, machine), { off: !may("add_project") }],
    ["page", "Open web page…", (cx) => view.ask(cx, {
      title: `Open web page on ${name}`, label: "Port", submit: "Open page", help: "A port or a port and a path, as 3000/docs.",
      make: (text) => {
        const page = pageOf(text);
        return page ? { type: "machine_open_page", no, ...page } : "Enter a port from 1 to 65535, and a path after it if you want one.";
      },
    }), { off: !online || !may("machine_open_page") }],
    ["rename", "Rename…", (cx) => view.ask(cx, { title: `Rename ${name}`, label: "Machine name", submit: "Rename", value: name, make: (text) => ({ type: "machine_rename", no, name: text }) }), { off: !may("machine_rename") }],
    ["remove", "Remove…", () => void send({ type: "machine_remove", no }), { off: !may("machine_remove") }],
    settings,
  ]);
}
