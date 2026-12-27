// Project setup templates: a harness, its model and which tools are on, under a name. A project follows one
// Live, or keeps the revision it was Pinned at. Only references are saved. To save a setup changes no project: those that
// follow it get what was saved when it is synced.

import { toast } from "deckhand";
import { pageId } from "./harnesses.js";
import { HARNESSES, barred, coreId, facts, harnessName, plural } from "./model.js";
import { beside, button, group, note, pill, row, said, wide } from "./parts.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {import("../../lib/protocol.gen.js").TemplateRow} TemplateRow */
/** @typedef {import("../../lib/protocol.gen.js").TemplateLink} TemplateLink */
/** @typedef {import("../../lib/protocol.gen.js").ToolChoice} ToolChoice */
/** @typedef {Partial<import("../../lib/protocol.gen.js").TemplateReply>} Replied */
/** @typedef {NonNullable<Settings["scoped"]>} Project */

/** What the project made otherwise itself, or took from a setup: what a new setup saves. @param {Settings} v @returns {ToolChoice[]} */
const chosenHere = (v) => (v.kit?.tools ?? []).filter(({ here, why }) => !["lock", "restricted", "missing"].includes(why) && (here !== "inherit" || why === "template")).map(({ tool, on }) => ({ tool, set: on ? "on" : "off" }));
/** A setup as the core has it now. @param {Settings} v @param {string} id */
const templateOf = (v, id) => v.views.tools?.templates.find(({ template }) => template === id);
/** Whether one that follows it has not what was saved last. @param {TemplateRow} template @param {TemplateLink} link */
const waits = (template, { applied_rev }) => applied_rev !== template.rev;

/** Saves this project's choices as a setup, or a setup under other words: its choices then stay as they are. @param {Settings} v @param {Context} cx @param {TemplateRow} [template] */
function askSetup(v, cx, template) {
  const project = v.scoped;
  const choices = template ? template.choices : chosenHere(v);
  const follows = template && v.views.tools.links.some((link) => link.template === template.template && link.pinned_rev === undefined);
  v.ask(cx, {
    title: template ? `Edit ${template.name}` : "Save this project's setup",
    description: `${plural(choices.length, "tool choice")} ${choices.length === 1 ? "goes" : "go"} with it: never a password or an approval.${follows ? " The projects that follow it keep what they have until you sync." : ""}`,
    submit: "Save setup",
    fields: [
      { key: "name", label: "Name", value: template?.name ?? "" },
      { key: "harness", label: "Agent", kind: "choice", value: pageId(template?.harness ?? "pi"), options: Object.keys(HARNESSES).map((id) => [id, harnessName(id)]) },
      { key: "model", label: "Model", hint: "As the agent itself names it. Empty is its own default.", value: template?.model ?? "", optional: true },
    ],
    check: () => (template && !templateOf(v, template.template) ? "This setup is gone." : ""),
    warn: () => (template && templateOf(v, template.template)?.rev !== template.rev ? "It was changed meanwhile: saving replaces its name, agent and model." : ""),
    // (the choices are not in the form: they are those that it has by then)
    run: ({ name, harness, model }) => ({ type: "library.template_save", name, harness: coreId(harness), ...(model && { model }), ...(template ? { template: template.template, choices: templateOf(v, template.template)?.choices ?? choices } : { choices, created_from: project.id }) }),
  });
}

/** What a setup does in a place: how many of its choices are there, and why the others are not. @param {TemplateLink | undefined} link */
function summary(link) {
  if (!link) return "";
  const { applied, blocked, overridden, changes } = link;
  const why = (/** @type {string} */ tool) => changes.find((one) => one.tool === tool)?.why_not;
  const say = (/** @type {string[]} */ tools, /** @type {string} */ words) => tools.map((tool) => `${tool}: ${words}${why(tool) ? ` (${why(tool)})` : ""}`);
  return facts(`${applied.length} of ${plural(applied.length + blocked.length + overridden.length, "choice")} apply`, [...say(blocked, "Blocked"), ...say(overridden, "The project chose otherwise")].join("; "));
}

/** The core first says what it would change in the project. @param {Settings} v @param {Context} cx @param {TemplateRow} template @param {Project} project */
const applySetup = (v, cx, { template, name, rev }, { id, name: where }) =>
  v.load(cx, { type: "library.template_apply", template, place: { project: id }, pinned: false, preview: true }, (/** @type {Replied} */ { links, rev: seen = rev }, cx) =>
    v.ask(cx, {
      title: `Use ${name} in ${where}`,
      description: summary(links?.[0]),
      submit: "Use setup",
      fields: [{ key: "mode", label: "Later edits of it", kind: "choice", value: "live", options: [["live", "Follow them (Live)"], ["pinned", `Keep revision ${seen} (Pinned)`]] }],
      check: () => (!v.projectOf(id) ? `${where} is gone.` : templateOf(v, template)?.rev !== seen ? "This setup was changed since: close this, and look again at what it would do." : ""),
      run: ({ mode }) => ({ type: "library.template_apply", template, place: { project: id }, pinned: mode === "pinned" }),
    }),
  );

/** Has those that follow a setup get what was saved of it. @param {Settings} v @param {Context} cx @param {TemplateRow} template */
const sync = (v, cx, { template }) =>
  v.do(cx, { type: "library.template_sync", template }, (/** @type {Replied} */ { links = [] }) => {
    const left = links.reduce((sum, { blocked, overridden }) => sum + blocked.length + overridden.length, 0);
    left > 0 ? toast(`Synced, but for ${plural(left, "choice")}: each project says which`, "warning") : toast("Synced", "success");
  });

/** @param {Settings} v @param {TemplateRow} template @param {number} i @param {Project | undefined} project @param {TemplateLink[]} links */
function setupGroup(v, template, i, project, links) {
  const id = `setup-${i}`;
  const own = links.find(({ place }) => project && "project" in place && place.project === project.id);
  const mine = own?.template === template.template ? own : null;
  const live = links.filter((link) => link.template === template.template && link.pinned_rev === undefined);
  const late = live.filter((link) => waits(template, link)).length;
  const nameOf = (/** @type {TemplateLink} */ { place }) => ("project" in place ? v.views.projects?.[place.project]?.name ?? "A project that is gone" : "Chats");
  const where = !project
    ? row(`${id}-here`, "No project chosen", "Choose one above to use it there.", beside())
    : mine
      ? row(
          `${id}-here`,
          `In ${project.name}`,
          mine.pinned_rev === undefined ? "Follows this setup's edits, each time it is synced." : `Keeps revision ${mine.pinned_rev}: later edits do not apply.`,
          beside(
            pill(mine.pinned_rev !== undefined ? ["neutral", "Pinned"] : waits(template, mine) ? ["warning", "Sync pending"] : ["success", "Live"]),
            button(`${id}-unlink`, "Unlink", (cx) => v.do(cx, { type: "library.template_unlink", place: mine.place }, () => toast("Unlinked: the choices stay, as the project's own")), { variant: "ghost", disabled: !v.may("library.template_unlink") }),
          ),
        )
      : row(
          `${id}-here`,
          `Not used in ${project.name}`,
          own ? "The project follows another setup. Unlink that first." : "",
          button(`${id}-apply`, "Use it here…", (cx) => applySetup(v, cx, template, project), { disabled: !v.may("library.template_apply") || Boolean(own) }),
        );
  return group(
    template.name,
    facts(harnessName(pageId(template.harness)), template.model, `Revision ${template.rev}`, plural(template.choices.length, "tool choice")),
    where,
    mine && wide(note(summary(mine))),
    live.length > 0 &&
      row(
        `${id}-live`,
        `${plural(live.length, "project")} ${live.length === 1 ? "follows" : "follow"} it`,
        facts(live.map(nameOf).join(", "), late > 0 && `${late} without its last edit`),
        button(`${id}-sync`, "Sync now", (cx) => sync(v, cx, template), { disabled: !v.may("library.template_sync") }),
      ),
    row(`${id}-words`, "Name, agent and model", "", button(`${id}-change`, "Edit…", (cx) => askSetup(v, cx, template), { variant: "ghost", disabled: !v.may("library.template_save") })),
  );
}

/** @param {Settings} v @param {unknown} [_now] what the lists beside it are drawn from */
export function setups(v, _now) {
  const { tools } = v.views;
  const project = v.scoped;
  const why = barred(v, "library.template_save", "Setups");
  return [
    group(
      "Project setups",
      "An agent, its model and its tools under a name, to use again in another project.",
      why && said(why),
      tools?.templates_problem && said(tools.templates_problem, "danger"),
      !tools ? said("Not read yet") : !tools.templates_problem && tools.templates.length === 0 && said("None is saved yet."),
      project && v.kit?.error && said(v.kit.error, "danger"),
      row(
        "setup-new",
        project ? `Save ${project.name}'s setup` : "Save a project's setup",
        project ? "Its own tool choices, for other projects to use." : "Choose a project above first.",
        button("setup-save", "Save setup…", (cx) => askSetup(v, cx), { disabled: !v.may("library.template_save") || !project || !v.fresh }),
      ),
    ),
    (tools?.templates ?? []).map((template, i) => setupGroup(v, template, i, project, tools.links)),
  ];
}
