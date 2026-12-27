// What is shared, and with whom. Which projects something is for: all, the one that is chosen, or some that are ticked. The
// core goes by their ids; an empty list of them would be every project, so ticking none is not an answer. And which plugins
// of other machines may draw their panels here.

import { command, toast } from "deckhand";
import { able, facts, lacking, went, when, whyNot } from "./model.js";
import { beside, button, group, pill, row, said } from "./parts.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {import("../../lib/protocol.gen.js").PluginRow} PluginRow */
/** One version of a plugin on one machine: what the user says yes to, and nothing less. @typedef {{ machine: string, plugin: string, package: string }} Panel */

/** @param {Settings} v @param {string[]} ids @returns {[string, string][]} */
const known = (v, ids) => {
  const projects = v.localProjects().map(({ id, name }) => /** @type {[string, string]} */ ([id, name]));
  // one that is not here any more is still in the list, or saving would drop it unsaid
  return [...projects, ...ids.filter((id) => !projects.some(([own]) => own === id)).map((id) => /** @type {[string, string]} */ ([id, v.views.projects?.[id]?.name ?? id]))];
};

/**
 * The fields that ask it. `ids`: the projects it is for now; none is every project.
 * @param {Settings} v
 * @param {string[]} ids
 * @param {{ id: string, name: string }} [here]
 * @returns {import("./main.js").Field[]}
 */
export function projectFields(v, ids = [], here = v.scoped ?? v.projectOf(v.planTarget.id)) {
  const only = here && ids.length === 1 && ids[0] === here.id;
  return [
    { key: "access", label: "Projects", kind: "choice", value: ids.length === 0 ? "all" : only ? "here" : "some", options: [["all", "Every project"], ...(here ? [["here", `Only ${here.name}`]] : []), ["some", "Only some…"]] },
    { key: "projects", label: "Which projects", kind: "many", value: ids.join("\n"), options: known(v, ids), when: ({ access }) => access === "some" },
  ];
}

/**
 * The projects that were chosen: none for every project. `here` is the one that was offered when it was asked.
 * @param {Record<string, string>} values @param {string} [here]
 */
export const projectsIn = ({ access, projects }, here) => (access === "all" ? [] : access === "here" ? [here] : projects.split("\n").filter(Boolean));

/** Whether a project that was offered is still one. @param {Settings} v @param {{ id: string } | undefined} project */
export const isThere = (v, project) => Boolean(project && v.projectOf(project.id));

// ---- the panels of other machines' plugins ----

/** The same version, on the same machine. @param {Panel} a @param {Panel} b */
const same = (a, b) => a.machine === b.machine && a.plugin === b.plugin && a.package === b.package;
/** @param {Settings} v @param {string} id */
const machineName = (v, id) => v.views.workspaces?.machines.find((one) => one.machine === id)?.name ?? `a machine that is gone (${id})`;
const short = (/** @type {Panel} */ panel) => panel.package.slice(0, 12);

/** What there is to say yes to: of each plugin with panels the version that runs there. An edit there is none until it is approved there. @param {Settings} v */
const offered = (v) =>
  Object.values(v.views.plugins ?? {}).flatMap(({ about }) => {
    const [plugin, machine] = about.plugin.split("@");
    return machine && about.approved && !about.archived && about.adds?.panes.some(({ kind }) => kind === "panel") ? [{ machine, plugin, package: about.approved, name: about.name || plugin, version: about.version }] : [];
  });

/** The user's yes to these, by the plugin's id on its machine. @param {Settings} v */
const approvals = (v) => (v.views.settings?.remote_panels ?? []).map((one) => ({ ...one, plugin: one.plugin.split("@")[0] }));

/**
 * Has the window ask the user, in a prompt of Deckhand's own that no panel can answer, about just this version. It is taken
 * in the click itself, never after an `await`.
 * @param {Settings} v @param {Context} cx @param {Panel} panel
 */
function review(v, cx, { machine, plugin, package: hash }) {
  if (!able(v, "plugin.revoke_remote_panel")) return;
  v.sending += 1;
  cx.notify();
  const prompt = /** @type {(request: Panel & { type: "review_remote_panel" }) => Promise<import("../../lib/store.js").Ended>} */ (/** @type {unknown} */ (command));
  const asked = prompt({ type: "review_remote_panel", machine, plugin, package: hash });
  cx.spawn(async (cx) => {
    const ended = await asked;
    v.sending -= 1;
    if (!went(ended)) toast(whyNot(ended) || "Deckhand could not ask that", ended.end === "unknown" ? "warning" : "danger");
    cx.notify();
  });
}

/** Asks before it is taken back: that goes by the package alone, so it is said where else it ends. @param {Settings} v @param {Context} cx @param {Panel} panel @param {string} name */
const takeBack = (v, cx, panel, name) =>
  v.confirm(cx, {
    title: `Stop showing ${name} here?`,
    get message() {
      const all = approvals(v).filter((one) => one.package === panel.package).map((one) => `${one.plugin} of ${machineName(v, one.machine)}`);
      return `Its panel is not drawn on this Mac any more, until you review it again. This ends for: ${(all.length > 0 ? all : [`${panel.plugin} of ${machineName(v, panel.machine)}`]).join(", ")}. Nothing changes on another machine.`;
    },
    label: "Take back",
    command: { type: "plugin.revoke_remote_panel", package: panel.package },
  });

/** Which of them may draw here: each version by itself, on its machine. @param {Settings} v */
export function remotePanels(v) {
  const [plugins, given] = [offered(v), approvals(v)];
  // (who may take it back is who may give it)
  const may = able(v, "plugin.revoke_remote_panel");
  const act = (/** @type {string} */ id, /** @type {string} */ label, /** @type {(cx: Context) => void} */ on) => button(id, label, on, { variant: "ghost", disabled: !may });
  const back = (/** @type {Panel} */ one, /** @type {string} */ name, /** @type {string} */ id) => act(`${id}-back`, "Take back…", (cx) => takeBack(v, cx, one, name));
  const idOf = (/** @type {Panel} */ one) => `panel-${one.machine}-${one.plugin}-${short(one)}`;
  const gone = given.filter((one) => !plugins.some((own) => same(own, one)));
  const none = lacking(v.views.settings, v.views.settings?.remote_panels) === "Not read yet" || !v.views.plugins ? "Not read yet" : "None. A plugin that runs on another machine and has a panel is listed here.";
  return group(
    "Panels of other machines' plugins",
    "What you review here is drawn on this Mac, for that machine's plugin alone. Nothing of it runs here, and another version needs another yes.",
    (plugins.length + gone.length === 0 || !v.views.plugins || !v.views.settings) && said(none),
    v.views.settings &&
      plugins.map((one) => {
        const [is, id] = [given.some((own) => same(own, one)), idOf(one)];
        const before = !is && given.some((own) => own.machine === one.machine && own.plugin === one.plugin);
        return row(
          id,
          one.name,
          facts(machineName(v, one.machine), one.version && `v${one.version}`, short(one)),
          beside(pill(is ? ["success", "Shown here"] : before ? ["warning", "Another version"] : ["neutral", "Not shown here"]), is ? back(one, one.name, id) : act(`${id}-review`, "Review…", (cx) => review(v, cx, one))),
        );
      }),
    v.views.plugins && gone.map((one) => row(idOf(one), one.plugin, facts(machineName(v, one.machine), short(one), `Approved ${when(one.at / 1000)}`), beside(pill(["neutral", "Not running there"]), back(one, one.plugin, idOf(one))))),
  );
}
