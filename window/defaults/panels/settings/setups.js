// Project setup templates: a harness, its model and which tools are on, under a name. A project follows one
// Live, with every later edit of it, or keeps the revision it was Pinned at. Only references are saved.

import { toast } from "deckhand";
import { HARNESSES, facts, harnessName, plural } from "./model.js";
import { beside, button, group, note, pill, row, said, wide } from "./parts.js";

/** What a selection would do in a project, but for those that apply. */
const STATUS = { blocked: "Blocked", missing: "Missing", overridden_locally: "The project chose otherwise", unmanaged: "The agent's own" };
/** The sources of a choice the project made itself, or took from a setup: what a new setup saves. */
const OWN = ["workspace", "template"];

const chosenHere = (v) => (v.catalog?.tools ?? []).filter(({ resolution }) => OWN.includes(resolution.source)).map(({ resolution }) => `${resolution.id}=${resolution.on ? "on" : "off"}`);
const kept = (template) => (template.selections ?? []).map(({ id, mode }) => `${id}=${mode}`);

/** Saves this project's choices as a setup, or a setup under other words: its selections then stay as they are. */
function askSetup(v, cx, template) {
  const selections = template ? kept(template) : chosenHere(v);
  v.ask(cx, {
    title: template ? `Edit ${template.name}` : "Save this project's setup",
    description: `${plural(selections.length, "tool choice")} ${selections.length === 1 ? "goes" : "go"} with it: never a password or an approval.`,
    submit: "Save setup",
    fields: [
      { key: "name", label: "Name", value: template?.name ?? "" },
      { key: "harness", label: "Agent", kind: "choice", value: template?.harness ?? "pi", options: Object.keys(HARNESSES).map((id) => [id, harnessName(id)]) },
      { key: "model", label: "Model", hint: "As the agent itself names it. Empty is its own default.", value: template?.model ?? "", optional: true },
    ],
    run: ({ name, harness, model }) => ({ type: "setup_template_save", ...(template && { id: template.id }), name, harness, ...(model && { model }), selections }),
  });
}

const summary = (items = []) => {
  const others = items.filter(({ status }) => status !== "applies");
  return facts(`${items.length - others.length} of ${plural(items.length, "choice")} apply`, others.map(({ id, status, reason }) => `${id}: ${STATUS[status] ?? status}${reason ? ` (${reason})` : ""}`).join("; "));
};

/** The core first says what it would change in the project. */
const applySetup = (v, cx, template, { id, name }) =>
  v.load(cx, { type: "setup_template_apply", template_id: template.id, project_id: id, preview: true }, ({ preview }, cx) =>
    v.ask(cx, {
      title: `Use ${template.name} in ${name}`,
      description: summary(preview?.items),
      submit: "Use setup",
      fields: [{ key: "mode", label: "Later edits of it", kind: "choice", value: "live", options: [["live", "Follow them (Live)"], ["pinned", `Keep revision ${template.rev} (Pinned)`]] }],
      run: ({ mode }) => ({ type: "setup_template_apply", template_id: template.id, project_id: id, mode }),
    }),
  );

function setupGroup(v, template, i, project, links) {
  const id = `setup-${i}`;
  const own = links.find((link) => project && link.project === project.id);
  const mine = own?.template === template.id ? own : null;
  const live = links.filter((link) => link.template === template.id && link.mode === "live");
  const off = { disabled: !v.manages };
  const where = !project
    ? row(`${id}-here`, "No project chosen", "Choose one above to use it there.", beside())
    : mine
      ? row(
          `${id}-here`,
          `In ${project.name}`,
          mine.mode === "live" ? "Follows this setup's edits." : `Keeps revision ${mine.pinned_rev}: later edits do not apply.`,
          beside(
            pill(mine.mode !== "live" ? ["neutral", "Pinned"] : mine.applied_rev === template.rev ? ["success", "Live"] : ["warning", "Sync pending"]),
            button(`${id}-unlink`, "Unlink", (cx) => v.do(cx, { type: "setup_template_unlink", project_id: project.id }, () => toast("Unlinked: the choices stay, as the project's own")), { variant: "ghost", ...off }),
          ),
        )
      : row(
          `${id}-here`,
          `Not used in ${project.name}`,
          own ? "The project follows another setup. Unlink that first." : "",
          button(`${id}-apply`, "Use it here…", (cx) => applySetup(v, cx, template, project), { disabled: !v.manages || Boolean(own) }),
        );
  return group(
    template.name,
    facts(harnessName(template.harness), template.model, `Revision ${template.rev}`, plural(kept(template).length, "tool choice")),
    where,
    mine && wide(note(summary(mine.preview?.items))),
    live.length > 0 &&
      row(
        `${id}-live`,
        `${plural(live.length, "project")} ${live.length === 1 ? "follows" : "follow"} it`,
        live.map(({ label }) => label).join(", "),
        button(`${id}-sync`, "Sync now", (cx) => v.do(cx, { type: "setup_template_sync", template_id: template.id }, () => toast("Synced", "success")), off),
      ),
    row(`${id}-words`, "Name, agent and model", "", button(`${id}-change`, "Edit…", (cx) => askSetup(v, cx, template), { variant: "ghost", ...off })),
  );
}

export function setups(v) {
  const { items = [], links = [], error } = v.setups.value ?? {};
  const found = v.localProjects().find(({ id }) => id === v.project);
  const project = found && { id: found.id, name: found.label || found.name };
  return [
    group(
      "Project setups",
      "An agent, its model and its tools under a name, to use again in another project.",
      error && said(error, "danger"),
      items.length === 0 && said("None is saved yet."),
      row(
        "setup-new",
        project ? `Save ${project.name}'s setup` : "Save a project's setup",
        project ? "Its own tool choices, for other projects to use." : "Choose a project above first.",
        button("setup-save", "Save setup…", (cx) => askSetup(v, cx), { disabled: !v.manages || !project || !v.catalog?.tools }),
      ),
    ),
    items.map((template, i) => setupGroup(v, template, i, project, links)),
  ];
}
