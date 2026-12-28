// The tools themselves: skills, prompts, MCP servers, extensions, subagents, mods and setups, a kind to a tab, to
// make, copy in, edit and remove them. Where each is on is in library.js. MCP servers and plugins are their harness's
// own: Deckhand has no command that changes them, so they are listed with the way to do it there.

import { InlineEditRow, SearchInput, Select, Text } from "deckhand-ui";
import { run, toast } from "deckhand";
import { openFile } from "./files.js";
import { pageId } from "./harnesses.js";
import { HARNESSES, TABS, barred, coreId, described, facts, harnessName, held, plural, titled, valueOf, whyNot } from "./model.js";
import { beside, button, dim, group, lead, line, note, paged, pill, row, said, spot, wide } from "./parts.js";
import { setups } from "./setups.js";
import { isThere, projectFields, projectsIn } from "./sharing.js";
import { setting } from "./switches.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("./main.js").Command} Command */
/** @typedef {import("./main.js").Ended} Ended */
/** @typedef {import("./main.js").Field} Field */
/** @typedef {import("./main.js").Values} Values */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {import("../../lib/protocol.gen.js").AdoptReply} AdoptReply */
/** @typedef {import("../../lib/protocol.gen.js").AgentProfileListReply} AgentProfileListReply */
/** @typedef {import("../../lib/protocol.gen.js").NativeRow} NativeRow */
/** @typedef {import("../../lib/protocol.gen.js").PluginRow} PluginRow */
/** @typedef {import("../../lib/protocol.gen.js").ProfileFields} ProfileFields */
/** @typedef {import("../../lib/protocol.gen.js").ProfileRow} ProfileRow */
/** @typedef {import("../../lib/protocol.gen.js").ProfileScope} ProfileScope */
/** @typedef {import("../../lib/protocol.gen.js").SkillListReply} SkillListReply */
/** @typedef {import("../../lib/protocol.gen.js").SkillRow} SkillRow */
/** @typedef {NonNullable<SkillRow["scope"]>} Scope */

const EXTENSIONS = ["guardrails", "shell", "agents", "model_rules", "action_items"];
const THINKING = ["off", "minimal", "low", "medium", "high", "xhigh"];
const quiet = /** @type {const} */ ({ variant: "ghost" });
const choice = /** @type {const} */ ("choice");

/** `a, b` or lines as a list. @param {string} text */
const listed = (text) => text.split(/[,\n]/).map((one) => one.trim()).filter(Boolean);
/** @param {string[]} [list] */
const joined = (list) => (list ?? []).join(", ");
/** What is named, of what can be about all: nothing for all. @param {object | undefined} which @param {string} key @returns {string[]} */
const named = (which, key) => (which && key in which ? which[key] : []);
/** The names that are named, or all when there is none. @template {string} K @param {K} key @param {string[]} list */
const orAll = (key, list) => /** @type {{ all: true } | { [key in K]: [string, ...string[]] }} */ (list.length > 0 ? { [key]: list } : { all: true });

// ---- what a page is drawn from ----

/** @typedef {ReturnType<typeof reading>} Reading */

/**
 * What every row asks for, read once for each time a page is drawn. A control's value is asked of the window, and
 * a project is looked for among all of them: neither belongs in a loop over the tools. Only for drawing: a handler
 * runs later, and asks `v`.
 * @param {Settings} v
 */
function reading(v) {
  const words = v.finder.value().trim().toLowerCase().split(/\s+/).filter(Boolean);
  const harness = coreId(v.filters.harness.value() ?? "");
  const state = v.filters.state.value() ?? "all";
  return { words, harness, state, scoped: v.scoped, filtered: words.length > 0 || harness !== "" || state !== "all" };
}

/** Why it is not known which skills, subagents and servers there are; "" when it is. @param {Settings} v @param {unknown[]} [list] */
const unread = ({ views: { library } }, list = []) => (!library ? "Not read yet" : library.refreshing && list.length === 0 ? "Reading them…" : "");
/** Whether all of them are known, as they are now: nothing is done to all of them before that. @param {Settings} v */
const settled = ({ views: { library } }) => library?.refreshing === false;

// ---- finding one ----

/** Whether a tool is one of those looked for; what is not known of it leaves it in. @param {Settings} v @param {Reading} now */
function keeps(v, now, { name, path = "", projects = [], harnesses = [], archived = false, review = false, native = false } = /** @type {{ name: string, path?: string, projects?: string[], harnesses?: string[], archived?: boolean, review?: boolean, native?: boolean }} */ ({ name: "" })) {
  if (!now.filtered) return true;
  if (now.words.length > 0) {
    const about = [name, path, ...projects.flatMap((id) => [v.views.projects?.[id]?.name, v.views.projects?.[id]?.folder])].join(" ").toLowerCase();
    if (!now.words.every((word) => about.includes(word))) return false;
  }
  if (now.harness && harnesses.length > 0 && !harnesses.includes(now.harness)) return false;
  const local = projects.length > 0;
  return { all: true, library: !local && !native && !archived, local, review, archived }[now.state] ?? true;
}

/** @param {Settings} v @param {Context} cx */
const clear = (v, cx) => {
  v.finder.set_value("");
  v.filters.state.set_value("all");
  v.filters.harness.set_value("");
  v.sift(cx);
};

/** @param {Settings} v */
const filters = (v) => [
  SearchInput.new(v.finder).label("Find a tool").flex_1().min_w(180),
  Select.new(v.filters.harness).label("Harness").w(150).on_change((_, cx) => void v.sift(cx)),
  Select.new(v.filters.state).label("Show").w(140).on_change((_, cx) => void v.sift(cx)),
];

/** What a card says when it has nothing: why that is not known, that there is none, or that the filters hide them. @param {Reading} now @param {string} text @param {string} [why] */
const none = (now, text, why) => said(why || (now.filtered ? "None that the filters leave." : text));

/** What `keep` leaves of a list, each with the number it has in the whole: the ids of its controls are made of that. @template T @param {T[]} list @param {(one: T) => boolean} keep */
const numbered = (list, keep) => list.map((one, i) => /** @type {[T, number]} */ ([one, i])).filter(([one]) => keep(one));

/** Those the harnesses keep themselves, of a kind. @param {Settings} v @param {NativeRow["kind"]} kind */
const natives = (v, kind) => (v.views.library?.native ?? []).filter((one) => one.kind === kind);

// ---- the forms ----

/** Whether it was refused because it is not any more what was read. @param {Ended} ended */
const isStale = (ended) => ended.end === "refused" && ended.refusal.code === "stale";
const LOOK = "It changed since, so nothing was done: close this, and look again.";
/** For a form about what was shown once: it can only be closed when that is not so any more. @param {Ended} ended */
const lookAgain = (ended) => (isStale(ended) ? LOOK : "");
/** What keeps a form from being sent, said also when nothing was typed. @param {(values: Values) => string} why */
const barring = (why) => ({ check: why, warn: why });

const NAME = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const NAMES = "Lower-case letters, digits, - and _.";
/** Why something can't be called that. @param {string} name @param {boolean} [taken] */
const misnamed = (name, taken) => (!name ? "" : taken ? "That name is taken: give another." : NAME.test(name) ? "" : `The name can't be that. ${NAMES}`);
/** What a harness calls it, as a name here. @param {string} name */
const slugOf = (name) => name.replace(/\.(md|toml)$/, "").toLowerCase().replace(/[^a-z0-9_]+/g, "-").replace(/^[-_]+|-+$/g, "").slice(0, 64) || "imported";
/** A name for a copy, when there is one of its own name already. @param {string} slug */
const another = (slug) => `${slug.slice(0, 55)}-imported`;

/** What there is to choose, and what is chosen now if that is none of it: it would be sent as another otherwise. @param {string[][]} options @param {string} [now] */
const withOwn = (options, now = "") => (options.some(([own]) => own === now) ? options : [...options, [now, titled(now)]]);

/** The harnesses something is for: ticking none is not an answer, as an empty list would be all of them. @param {string[]} harnesses @returns {Field[]} */
const harnessFields = (harnesses = []) => [
  { key: "every", label: "Agents", kind: choice, value: harnesses.length > 0 ? "some" : "all", options: [["all", "Every agent"], ["some", "Only some…"]] },
  { key: "harnesses", label: "Which agents", kind: "many", value: harnesses.join("\n"), options: harnesses.reduce(withOwn, Object.keys(HARNESSES).map((id) => [coreId(id), harnessName(id)])), when: ({ every }) => every === "some" },
];
/** @param {Values} values */
const harnessesIn = ({ every, harnesses }) => (every === "all" ? [] : harnesses.split("\n").filter(Boolean));

/** The project that a form offers by its name: the one chosen above, or the one on screen. @param {Settings} v */
const hereOf = (v) => v.scoped ?? v.projectOf(v.planTarget.id);
const GONE = "That project is gone: choose where it goes again.";

/** Where a skill goes, as the form has it. @param {Values} values @param {string} [here] @param {string[]} [models] what its file says of those, which the form does not ask */
function scopeIn(values, here, models = []) {
  const only = Object.entries({ projects: projectsIn(values, here), harnesses: values.every === undefined ? [] : harnessesIn(values), models }).filter(([, list]) => list.length > 0);
  return /** @type {Scope} */ (only.length > 0 ? Object.fromEntries(only) : { all: true });
}

/** How much of a text is said beside a form. */
const EXCERPT = 300;

/**
 * Edits a file as it is now. Only what was typed otherwise is sent, over the text that was read. Where that changed meanwhile
 * what was typed stays, and is saved by a second press, once what is there now was read and shown.
 * @template {{ text?: string }} T
 * @param {Settings} v @param {Context} cx @param {Command} read
 * @param {(reply: object) => T | undefined} find what it is in the answer
 * @param {(now: T) => { title: string, description?: string, warn?: string, summary?: (now: T) => string, fields: Field[], check?: (values: Values) => string }} make
 * @param {(now: T, values: Values, changed: (...keys: string[]) => boolean) => Command | false} command
 */
const editFile = (v, cx, read, find, make, command) =>
  v.load(cx, read, (reply, cx) => {
    let now = find(reply);
    if (!now) return toast("It could not be read: it may be gone", "danger");
    const { fields: asked, check, summary, ...form } = make(now);
    const fields = asked.map((one) => ({ ...one, value: one.value ?? "" })); // (a rule that the file does not have is an empty one)
    let was = Object.fromEntries(fields.map(({ key, kind, value }) => [key, kind === "area" ? value : value.trim()]));
    let [moved, reading, stale] = [false, false, false];
    const again = (/** @type {Context} */ cx, /** @type {boolean} */ told) => {
      const { form } = v;
      const over = (/** @type {Context} */ cx, /** @type {T | undefined} */ found, why = "It could not be read: it may be gone.") => {
        if (v.form !== form) return;
        reading = false;
        if (found) [now, moved, stale] = [found, told, false];
        v.set(cx, { problem: found ? "" : why });
      };
      reading = true;
      v.load(cx, read, (reply, cx) => over(cx, find(reply)), (ended, cx) => (over(cx, undefined, whyNot(ended) || undefined), true));
    };
    const shown = () => {
      const text = summary ? summary(now) : (now.text ?? "");
      return `${text.slice(0, EXCERPT)}${text.length > EXCERPT ? "…" : ""}`;
    };
    v.ask(cx, {
      submit: "Save",
      ...form,
      fields,
      check: (values) => (reading ? "Reading what is there now…" : stale ? "Could not read what is there now: close this, and try again." : (check?.(values) ?? "")),
      warn: () => (moved ? `It was changed meanwhile. Saving puts what you changed over what is there now: “${shown()}”` : ""),
      run: (values) => command(now, values, (...keys) => keys.some((key) => values[key] !== was[key])) || [],
      saved: (values) => {
        [was, moved, stale] = [values, false, false];
        const typed = v.values();
        if (Object.keys(values).some((key) => values[key] !== typed[key])) again(v.cx, false); // it stays open, over the file as it was just saved
      },
      refused: (ended, cx) => {
        if (!isStale(ended)) return "";
        stale = true;
        again(cx, true);
        return "It was changed meanwhile, so nothing was saved. Reading what is there now…";
      },
    });
  });

/** Says what came of what was copied or removed. @param {string} what @param {string} did */
const told = (what, did) => (/** @type {Partial<AdoptReply>} */ { items = [] }) => {
  const failed = items.filter((one) => one.failed);
  if (failed.length > 0) return toast(`Not ${did}: ${failed.map((one) => `${one.name} (${one.failed})`).join(", ")}`, "danger");
  const done = items.filter((one) => !one.skipped).length;
  if (done > 0) toast(`${plural(done, what)} ${did}`, "success");
};

/** What is done with an original that is copied in, if it can be put away. @param {boolean} can @param {string} label @param {string} archive @param {string} keep @returns {Field[]} */
const originalField = (can, label = "The original", archive = "Archive it (recommended)", keep = "Leave it there") => (can ? [{ key: "original", label, kind: choice, value: "archive", options: [["archive", archive], ["keep", keep]] }] : []);

// ---- prompts ----

/** The prompts there are: each is a file, which opens in an editor tab. @param {Settings} v @param {Reading} now */
function prompts(v, now) {
  const { kit } = v;
  const found = numbered(kit?.kinds.get("prompts") ?? [], ({ name, origin, project, harnesses }) => keeps(v, now, { name, path: origin, projects: project && [project], harnesses }));
  const why = !kit ? (v.views.offline ? "Not read yet" : "Reading them…") : "";
  return group(
    "Prompts",
    "What you can start with a word in an agent.",
    kit?.error ? said(kit.error, "danger") : found.length === 0 && none(now, "No prompts yet.", why),
    paged(v, "prompts", found, ([{ name, owner, origin, project }, i]) =>
      row(
        `prompts-${i}`,
        name,
        facts(owner, origin),
        beside(project && pill(["neutral", "Project only"]), origin?.startsWith("/") && button(`prompts-${i}-open`, "Open", (cx) => openFile(v, cx, origin), { ...quiet, disabled: !v.may("file.open") })),
      ),
    ),
    spot("prompt-new", row("prompt-add-row", "New prompt", "", button("prompt-add", "Write a prompt…", (cx) => askPrompt(v, cx), { disabled: !v.may("library.prompt_create") }))),
  );
}

/** @param {Settings} v @param {Context} cx */
const askPrompt = (v, cx) => {
  const { field, placed, gone } = placement(v);
  v.ask(cx, {
    title: "New prompt",
    description: "A prompt is a file of its own, which opens in an editor tab.",
    submit: "Create prompt",
    fields: [{ key: "name", label: "Name", hint: NAMES }, { key: "harness", label: "Agent", kind: choice, value: "pi", options: ["pi", "claude"].map((id) => [id, harnessName(id)]) }, field],
    check: (values) => gone(values) || misnamed(values.name),
    run: ({ name, harness, scope }) => ({ type: "library.prompt_create", name, harness, scope: placed(scope) }),
    then: (/** @type {Partial<import("../../lib/protocol.gen.js").PromptReply>} */ { path }, cx) => path && openFile(v, cx, path),
  });
};

// ---- skills ----

/** @param {SkillRow} skill */
const isArchived = ({ status }) => status === "archived";
/** Whether it has files that the user has not trusted as they are now: no agent gets those. @param {SkillRow} skill */
const untrusted = ({ files }) => files.count > 0 && (files.changed || !files.trusted);
/** The text that was read, for whatever changes it. @param {SkillRow} skill */
const textOf = ({ version, hash }) => ({ ...(version > 0 && { version }), ...(hash && { hash }) });

/** @param {Settings} v @param {Context} cx */
const askSkill = (v, cx) => {
  const here = hereOf(v);
  v.ask(cx, {
    title: "New skill",
    description: "A skill is a set of steps an agent reads when it needs them. It wants two numbered steps or more, and a section on Error Recovery.",
    submit: "Add skill",
    fields: [
      { key: "name", label: "Name", hint: NAMES },
      { key: "description", label: "When to use it" },
      ...projectFields(v, v.scoped ? [v.scoped.id] : []),
      { key: "body", label: "Steps", kind: "area", value: "1. \n2. \n\n## Error Recovery\n" },
    ],
    check: ({ name, access }) => (access === "here" && !isThere(v, here) ? GONE : misnamed(name)),
    run: ({ name, description, body, ...values }) => ({ type: "skill.write", op: "add", skill: name, description, body, scope: scopeIn(values, here?.id) }),
  });
};

/** The skill in what was read of it. @param {string} id @returns {(reply: Partial<SkillListReply>) => SkillRow | undefined} */
const skillIn = (id) => ({ skills }) => skills?.find(({ skill, text }) => skill === id && text !== undefined);

/** @param {Settings} v @param {Context} cx @param {SkillRow} skill */
const editSkill = (v, cx, { skill }) =>
  editFile(
    v, cx, { type: "skill.list", edit: skill }, skillIn(skill),
    ({ description, text }) => ({ title: `Edit ${skill}`, submit: "Save skill", fields: [{ key: "description", label: "When to use it", value: description }, { key: "body", label: "Steps", kind: "area", value: text }] }),
    (now, { description, body }, changed) => changed("description", "body") && { type: "skill.write", op: "update", skill, ...(changed("description") && { description }), ...(changed("body") && { body }), ...textOf(now) },
  );

/** @param {Settings} v @param {Context} cx @param {SkillRow} skill */
function shareSkill(v, cx, { skill }) {
  /** @type {{ id: string, name: string } | undefined} */
  let here;
  editFile(
    v, cx, { type: "skill.list", edit: skill }, skillIn(skill),
    ({ scope, other_projects: more = 0 }) => {
      here = hereOf(v);
      return {
        title: `Who gets ${skill}`,
        description: facts(
          !scope ? "Its rules cannot be read. Saving replaces them all." : "Written in the skill's own file. Where it does not apply, it cannot be turned on.",
          more > 0 && `It is for ${plural(more, "more project")} that cannot be listed here: saving drops ${more === 1 ? "it" : "them"}.`,
          named(scope, "models").length > 0 && `Only for ${joined(named(scope, "models"))}: that stays.`,
        ),
        summary: ({ scope: now, other_projects: extra = 0 }) =>
          now ? facts(...reach(v, named(now, "harnesses"), named(now, "projects")), extra > 0 && `${plural(extra, "more project")}`, named(now, "models").length > 0 && `Models: ${joined(named(now, "models"))}`) : "Rules cannot be read",
        fields: [...harnessFields(named(scope, "harnesses")), ...projectFields(v, named(scope, "projects"), here)],
        check: ({ access }) => (access === "here" && !isThere(v, here) ? GONE : ""),
      };
    },
    (now, values, changed) => {
      if (now.scope && !changed("every", "harnesses", "access", "projects")) return false;
      const projects = !now.scope || changed("access", "projects") ? projectsIn(values, here?.id) : named(now.scope, "projects");
      const harnesses = !now.scope || changed("every", "harnesses") ? harnessesIn(values) : named(now.scope, "harnesses");
      const only = Object.entries({ projects, harnesses, models: named(now.scope, "models") }).filter(([, list]) => list.length > 0);
      return { type: "skill.scope", skill, scope: /** @type {Scope} */ (only.length > 0 ? Object.fromEntries(only) : { all: true }), ...textOf(now) };
    },
  );
}

/** Copies a harness's own skill in: the core first says what it would copy, and is then held to that. @param {Settings} v @param {Context} cx @param {NativeRow} native */
const adoptSkill = (v, cx, { name: title, path, in_deckhand }) =>
  v.load(cx, { type: "skill.adopt", which: { source: path }, scope: { all: true } }, (/** @type {Partial<AdoptReply>} */ { items: [found] = [], digest }, cx) => {
    const here = hereOf(v);
    const slug = slugOf(found?.name ?? title);
    const isTaken = (/** @type {string} */ name) => (in_deckhand && name === slug) || Boolean(v.views.library?.skills.some(({ skill }) => skill === name));
    const taken = isTaken(slug);
    if (!found || found.failed || (found.skipped && !taken)) return toast(found?.failed ?? found?.skipped ?? "There is nothing to copy", "warning");
    const files = found.files?.length ?? 0;
    v.ask(cx, {
      title: `Copy ${title} into Deckhand`,
      description: `Deckhand manages the copy and shares it with every agent.${files > 0 ? ` ${plural(files, "more file")} ${files === 1 ? "goes" : "go"} with it.` : ""}${taken ? ` There is a skill ${slug} already, so this one needs another name.` : ""}`,
      submit: "Copy skill",
      fields: [{ key: "name", label: "Name", hint: NAMES, value: taken ? another(slug) : slug }, ...projectFields(v, v.scoped ? [v.scoped.id] : []), ...originalField(found.can_archive)],
      ...barring(({ name, access }) => (access === "here" && !isThere(v, here) ? GONE : misnamed(name, isTaken(name)))),
      run: ({ name, original, ...values }) => ({ type: "skill.adopt", which: { source: path }, scope: scopeIn(values, here?.id), digest, name, archive_source: original === "archive", links_too: original === "archive" }),
      then: told("skill", "copied"),
      refused: lookAgain,
    });
  });

/** Copies in every skill of the agents' own that Deckhand does not have. @param {Settings} v @param {Context} cx */
const adoptSkills = (v, cx) =>
  v.load(cx, { type: "skill.adopt", which: { all: true }, scope: { all: true } }, (/** @type {Partial<AdoptReply>} */ { digest, items = [] }, cx) => {
    const [all, left] = [items.filter((one) => !one.skipped && !one.failed), items.filter((one) => one.skipped || one.failed)];
    if (all.length === 0) return toast(left.length > 0 ? `There is none to copy: ${left.map((one) => `${one.name} (${one.failed ?? one.skipped})`).join(", ")}` : "There is none to copy", "warning");
    const seal = () => JSON.stringify(natives(v, "skill").filter((one) => !one.in_deckhand).map(({ harness, name, path, can_archive }) => [harness, name, path, can_archive]));
    const seen = seal();
    v.ask(cx, {
      title: "Copy every skill into Deckhand",
      description: facts(plural(all.length, "skill"), all.map(({ name }) => name).join(", "), left.length > 0 && `Not copied: ${left.map((one) => `${one.name} (${one.failed ?? one.skipped})`).join(", ")}`),
      submit: "Copy skills",
      fields: originalField(all.some((one) => one.can_archive), "The originals", "Archive them where possible (recommended)", "Leave them there"),
      ...barring(() => (settled(v) && seal() === seen ? "" : "They are not as they were shown any more: close this, and look again.")),
      run: ({ original }) => ({ type: "skill.adopt", which: { all: true }, scope: { all: true }, digest, archive_source: original === "archive", links_too: original === "archive" }),
      then: told("skill", "copied"),
      refused: lookAgain,
    });
  });

/** The skills whose files wait for the user. @param {SkillRow[]} [skills] */
const waitingIn = (skills = []) => skills.filter((skill) => !isArchived(skill) && untrusted(skill));
/** @param {Settings} v */
const waiting = (v) => waitingIn(v.views.library?.skills);

/** Reports the outcome of one or more `skill.trust` replies. @param {Partial<import("../../lib/protocol.gen.js").SkillsTrusted>} reply @param {Context} _cx @param {Partial<import("../../lib/protocol.gen.js").SkillsTrusted>[]} [replies] */
const trustResult = (reply, _cx, replies = [reply]) => {
  const trusted = replies.flatMap((one) => one.trusted ?? []);
  const failed = replies.flatMap((one) => one.failed ?? []);
  if (failed.length > 0) {
    const why = failed.map(({ skill, why }) => `${skill} (${why})`).join(", ");
    return toast(trusted.length > 0 ? `${plural(trusted.length, "skill")} trusted; not trusted: ${why}` : `Not trusted: ${why}`, "danger");
  }
  if (trusted.length > 0) toast(`${plural(trusted.length, "skill")} trusted`, "success");
};

/** Trusts all of them at once: just those returned by the fresh list, each bound to its file hash. @param {Settings} v @param {Context} cx */
const trustSkills = (v, cx) =>
  v.load(cx, { type: "skill.list" }, (/** @type {Partial<SkillListReply>} */ { skills = [] }, cx) => {
    const seal = (/** @type {SkillRow[]} */ list) => JSON.stringify(list.map(({ skill, files: { count, bytes, trusted, changed, hash } }) => [skill, count, bytes, trusted, changed, hash]));
    const all = waitingIn(skills);
    if (all.length === 0) return toast("There are no files left to trust");
    if (all.some(({ files }) => !files.hash)) return toast("Some skill files have no checksum yet: look again once they are read.", "warning");
    const seen = seal(all);
    v.ask(cx, {
      title: "Trust every changed file?",
      description: `${plural(all.length, "skill")} ${all.length === 1 ? "has" : "have"} files that changed since you trusted them: ${joined(all.map(({ skill }) => skill))}. Agents can read and run them after this.`,
      submit: "Trust all",
      fields: [],
      ...barring(() => (settled(v) && seal(waiting(v)) === seen ? "" : "They are not as they were shown any more: close this, and look again.")),
      run: () => all.map(({ skill, files }) => ({ type: "skill.trust", which: { skill }, files: files.hash })),
      then: trustResult,
      refused: (ended) => (isStale(ended) ? (ended.replies?.length ? "Some changed since, so the rest were not trusted: close this, and look again." : LOOK) : ""),
    });
  });

/**
 * Has a skill checked for a project, 0 for none. The answer is of that project: it is dropped when another is chosen by
 * then, or another check was asked for. `checks`: runs those that were shown.
 * @param {Settings} v @param {Context} cx @param {string} skill @param {string | 0} project @param {string} [checks]
 */
function verify(v, cx, skill, project, checks) {
  const own = (v.verifyGen += 1);
  v.do(cx, { type: "skill.verify", skill, ...(project && { project: /** @type {import("../../lib/protocol.gen.js").ProjectId} */ (project) }), ...(checks && { run: true, checks }) }, (data, cx) => {
    if (own === v.verifyGen && project === (v.scoped?.id ?? 0)) v.set(cx, { verified: { ...data, skill, project } });
  });
}

/** What the last check said, for the skill and the project it was of. @param {Settings} v @param {Settings["scoped"]} scoped @param {string} id @param {string} skill */
function verified(v, scoped, id, skill) {
  const found = v.verified;
  const project = scoped?.id ?? 0;
  if (found?.skill !== skill || found.project !== project) return [];
  const { problems = [], checks = [], missing = [], digest, state, last } = found;
  return [
    note(facts(problems.length > 0 ? "It is not well formed" : "It is well formed", checks.length > 0 && titled(state), missing.length > 0 && `Commands that are not here: ${joined(missing)}`), problems.length > 0 ? "danger" : "muted"),
    problems.map((problem) => note(problem, "danger")),
    checks.length > 0 && note(`Its checks: ${checks.map((words) => words.join(" ")).join("; ")}`),
    last?.results.map(({ command, state, output }) => [note(facts(command, titled(state)), state === "failed" ? "danger" : "muted"), state === "failed" && output && Text.new(output).size("sm").mono().wrap()]),
    checks.length > 0 && !scoped && note(v.page === "library" ? "To run these checks, open Add and edit tools → Skills & prompts. Choose a project and check this skill again." : "Choose a project above to run them in a copy of it."),
    checks.length > 0 && scoped && [note(`They run as you, in a copy of ${scoped.cwd}, and can reach your files and the network.`, "warning"), line(button(`${id}-run`, "Run the checks", (cx) => verify(v, cx, skill, project, digest), { disabled: !v.may("skill.verify") || state === "running" }))],
  ];
}

/** Who gets something, in words. @param {Settings} v @param {string[]} harnesses @param {string[]} projects */
const reach = (v, harnesses, projects) => [`Agents: ${harnesses.length > 0 ? joined(harnesses.map((id) => harnessName(pageId(id)))) : "all"}`, projects.length > 0 && `Projects: ${joined(projects.map((id) => v.views.projects?.[id]?.name ?? id))}`];

/** The harnesses whose agents get their own one of the same name instead. @param {SkillRow | ProfileRow} one */
const outdone = ({ shadowed_by = [] }) => {
  const wins = shadowed_by.filter((one) => one.wins).map(({ harness }) => harnessName(pageId(harness)));
  return wins.length > 0 && pill(["warning", `${joined(wins)} ${wins.length === 1 ? "uses its" : "use their"} own`]);
};

/** All that is known of a skill, and all that can be done with it. `scoped`: the project it would be checked in. @param {Settings} v @param {Settings["scoped"]} scoped @param {SkillRow} one @param {string} id */
function skillDetails(v, scoped, one, id) {
  const { skill, scope, locked, status, files } = one;
  const at = { skill, ...textOf(one) };
  const act = (/** @type {string} */ what, /** @type {string} */ label, /** @type {Command["type"]} */ type, /** @type {(cx: Context) => void} */ on, look = {}) => button(`${id}-${what}`, label, on, { ...look, disabled: !v.may(type) });
  const send = (/** @type {string} */ what, /** @type {string} */ label, /** @type {Command} */ command, look = {}) => act(what, label, command.type, (cx) => v.do(cx, command), look);
  const ask = (/** @type {string} */ what, /** @type {string} */ label, /** @type {string} */ title, /** @type {string} */ message, /** @type {Command} */ command, look = {}) => act(what, label, command.type, (cx) => v.confirm(cx, { title, message, label: label.replace(/( for good)?…$/, ""), command, then: told("skill", "removed") }), look);
  const actions = isArchived(one)
    ? [
        send("archive", "Restore", { type: "skill.write", op: "unarchive", ...at }),
        ask("remove", "Delete for good…", `Delete ${skill} for good?`, "The skill and its files are deleted. This cannot be undone.", { type: "skill.purge", skill, ...(one.version > 0 && { version: one.version }) }, quiet),
      ]
    : [
        act("edit", "Edit…", "skill.write", (cx) => editSkill(v, cx, one)),
        act("share", "Who gets it…", "skill.scope", (cx) => shareSkill(v, cx, one)),
        status === "draft" ? send("activate", "Activate", { type: "skill.graduate", ...at }) : ask("archive", "Archive…", `Archive ${skill}?`, "No agent gets it any more. It stays in the list, and you can restore it.", { type: "skill.write", op: "archive", ...at }),
        send("lock", locked ? "Unlock" : "Lock", { type: "skill.write", op: "update", ...at, locked: !locked }, quiet),
        untrusted(one) && button(`${id}-trust`, "Trust its files", (cx) => files.hash && v.do(cx, { type: "skill.trust", which: { skill }, files: files.hash }, trustResult), { disabled: !v.may("skill.trust") || !files.hash }),
        act("verify", "Check it", "skill.verify", (cx) => verify(v, cx, skill, scoped?.id ?? 0), quiet),
        ask("remove", "Remove…", `Remove ${skill}?`, "No agent gets it any more. A copy is kept, to restore it from.", { type: "skill.remove", skill, ...(one.version > 0 && { version: one.version }) }, quiet),
      ];
  return wide(note(facts(one.path, one.version > 0 && `Version ${one.version}`, locked && "Locked", ...(scope ? reach(v, named(scope, "harnesses"), named(scope, "projects")) : ["Its rules cannot be read, so no agent gets it"]))), line(actions), verified(v, scoped, id, skill));
}

/** @type {Record<SkillRow["status"], ["neutral" | "success" | "info" | "warning", string]>} */
const SKILL_STATE = { archived: ["neutral", "Archived"], active: ["success", "Active"], draft: ["info", "Draft"], stale: ["warning", "Stale"] };

/** @param {Settings} v @param {Reading} now @param {SkillRow} skill */
function skillRows(v, now, skill) {
  const id = `skill:${skill.skill}`; // (by its name: the list may change under what is unfolded)
  const open = v.unfolded === id;
  return [
    row(
      id,
      skill.skill,
      skill.description,
      beside(
        !isArchived(skill) && untrusted(skill) && pill(["warning", "Files changed"]),
        outdone(skill),
        pill(!isArchived(skill) && !skill.scope ? ["danger", "Unreadable rules"] : SKILL_STATE[skill.status] ?? ["neutral", titled(skill.status)]),
        button(`${id}-more`, open ? "Less" : "More", (cx) => v.unfold(id, cx), quiet),
      ),
    ),
    open && skillDetails(v, now.scoped, skill, id),
  ];
}

/** A skill in a harness's own folder. @param {Settings} v @param {NativeRow} native @param {number} i */
function nativeSkill(v, native, i) {
  const { name, harness, path, in_deckhand, links = [] } = native;
  const id = `native-skill-${i}`;
  const agent = harnessName(pageId(harness));
  const remove = (/** @type {Context} */ cx) =>
    v.confirm(cx, {
      title: `Remove ${name}?`,
      message: `${agent} no longer has it. A copy is kept, to restore it from.${links.length > 0 ? ` ${plural(links.length, "link")} to it ${links.length === 1 ? "goes" : "go"} too.` : ""}`,
      label: "Remove",
      command: { type: "skill.remove", skill: name, native: path, ...(links.length > 0 && { links_too: true }) },
      then: told("skill", "removed"),
    });
  return row(
    id,
    name,
    facts(native.description, agent, native.account, path),
    beside(
      native.shadows ? pill(["warning", "Used instead of Deckhand's"]) : in_deckhand && pill(["neutral", "Name is taken"]),
      button(`${id}-adopt`, in_deckhand ? "Copy under another name…" : "Copy into Deckhand…", (cx) => adoptSkill(v, cx, native), { disabled: !path || !v.may("skill.adopt") }),
      button(`${id}-remove`, "Remove…", remove, { ...quiet, disabled: !path || native.can_remove === false || !v.may("skill.remove") }),
    ),
  );
}

/** How many of what was removed are shown at a time. */
const REMOVED_PAGE = 20;

/** What was removed, or put away when it was copied in, and can come back: one row, until it is opened. (The instructions' are on their page.) @param {Settings} v */
const removed = (v) => {
  const { backups = [], error } = v.adoptions ?? {};
  const all = backups.filter(({ kind, archived, restored }) => kind !== "instructions" && archived && !restored);
  if (all.length === 0 && !error) return null;
  const open = v.unfolded === "removed";
  return group(
    "Removed",
    "",
    error && said(error, "danger"),
    all.length > 0 && row("removed", `Removed backups (${all.length})`, "Copies of what was removed, to restore it from.", button("removed-more", open ? "Hide" : "Show", (cx) => v.unfold("removed", cx), quiet)),
    open && paged(v, "removed", all, ({ backup, name, source }, i) =>
      row(
        `removed-${i}`,
        name,
        source,
        beside(
          button(`removed-${i}-restore`, "Restore", (cx) => v.do(cx, { type: "library.adoption_restore", backup }), { disabled: !v.may("library.adoption_restore") }),
          button(`removed-${i}-purge`, "Delete for good…", (cx) => v.confirm(cx, { title: "Delete this copy for good?", message: `${source ?? name} can then not come back.`, label: "Delete", command: { type: "library.adoption_purge", backup } }), { ...quiet, disabled: !v.may("library.adoption_purge") }),
        ),
      ), REMOVED_PAGE),
  );
};

/** @param {Settings} v @param {Reading} now */
function skills(v, now) {
  const all = v.views.library?.skills ?? [];
  const mine = all.filter((skill) => keeps(v, now, { name: `${skill.skill} ${skill.description}`, path: skill.path, projects: named(skill.scope, "projects"), harnesses: named(skill.scope, "harnesses"), archived: isArchived(skill), review: !isArchived(skill) && untrusted(skill) }));
  const own = natives(v, "skill");
  const found = numbered(own, ({ name, path, harness, also = [], project }) => keeps(v, now, { name, path, projects: project && [project], harnesses: [harness, ...also], native: true }));
  const changed = waiting(v).length;
  const adopt = { disabled: !settled(v) || !v.may("skill.adopt") };
  return [
    group(
      "Shared skills",
      "One copy, for every agent.",
      mine.length === 0 && none(now, "No skills yet.", unread(v, all)),
      paged(v, "skills", mine, (skill) => skillRows(v, now, skill)),
      changed > 0 && row("skills-changed", "Changed files", `${plural(changed, "skill")} with files you have not trusted yet.`, button("skills-trust-all", "Trust all…", (cx) => trustSkills(v, cx), { disabled: !settled(v) || !v.may("skill.trust") })),
      spot("skills", spot("skill-new", row("skill-add-row", "New skill", now.scoped ? `For ${now.scoped.name}, unless you say otherwise.` : "", button("skill-add", "Write a skill…", (cx) => askSkill(v, cx), { disabled: !v.may("skill.write") })))),
    ),
    found.length > 0 && group("In the agents' own folders", "Copy one into Deckhand to share it.", paged(v, "native-skills", found, ([native, i]) => nativeSkill(v, native, i)), own.some((one) => !one.in_deckhand) && row("skills-all", "All of them", "", button("skills-adopt-all", "Copy all…", (cx) => adoptSkills(v, cx), adopt))),
    removed(v),
    prompts(v, now),
  ];
}

// ---- what the harnesses keep themselves ----

/** How each harness is told of a server. */
export const MCP = {
  claude: ["claude mcp add --scope user <name> -- <command>", "claude mcp remove --scope user <name>"],
  codex: ["codex mcp add <name> -- <command>", "codex mcp remove <name>"],
};

/** @param {Settings} v @param {Reading} now */
function mcp(v, now) {
  const servers = natives(v, "mcp_server");
  const kept = numbered(servers, ({ name, path, harness, project }) => keeps(v, now, { name, path, projects: project && [project], harnesses: [harness] }));
  return [...new Set([...Object.keys(MCP), ...servers.map(({ harness }) => harness)])].map((harness) => {
    const own = kept.filter(([server]) => server.harness === harness);
    const agent = harnessName(pageId(harness));
    return group(
      `${agent}'s MCP servers`,
      `Kept in ${agent}'s own settings, which only it changes.`,
      own.length === 0 && none(now, "None.", unread(v, servers)),
      paged(v, `mcp-${harness}`, own, ([{ name, account, path, transport }, i]) =>
        row(`mcp-${i}`, name, facts(account, path), beside(pill(["neutral", transport || "Server"]), path && button(`mcp-${i}-open`, "Open its file", (cx) => openFile(v, cx, path), { ...quiet, disabled: !v.may("file.open") }))),
      ),
      MCP[harness] &&
        spot(harness === "claude" && "claude_mcp", row(
          `mcp-${harness}-how`,
          "Add or remove one",
          "In a terminal. Fill in the name and the command.",
          line(MCP[harness].map((command, i) => button(`mcp-${harness}-${i ? "remove" : "add"}`, i ? "Copy remove command" : "Copy add command", (cx) => cx.write_to_clipboard(command), quiet))),
        )),
    );
  });
}

/** @param {Settings} v @param {Reading} now */
function plugins(v, now) {
  const all = natives(v, "plugin");
  const kept = numbered(all, ({ name, harness }) => keeps(v, now, { name, harnesses: [harness] }));
  return [
    group("Deckhand's extensions for pi", "Loaded with every pi tab. The switch is for every project.", EXTENSIONS.map((name) => setting(v, `pi_ext_${name}`, { disabled: !v.may("agent.extension") }))),
    group(
      "Plugins",
      "Kept by the agent they belong to: /plugin in Claude Code, and Codex's own settings.",
      kept.length === 0 && spot("claude_plugins", spot("codex_plugins", none(now, "None installed.", unread(v, all)))),
      paged(v, "plugins", kept, ([{ name, harness, account, on }, i], at) => {
        const one = row(`plugin-${i}`, name, facts(harnessName(pageId(harness)), account), pill(on === undefined ? ["neutral", "Not known"] : on ? ["success", "On"] : ["neutral", "Off"]));
        return at === 0 ? spot("claude_plugins", spot("codex_plugins", one)) : one;
      }),
    ),
  ];
}

// ---- subagents ----

/** For whom a subagent or a prompt is made or copied: every project, or the one chosen above. That is fixed when it is asked, and it has to be there still when it is sent. @param {Settings} v */
function placement(v) {
  const project = v.scoped;
  return {
    /** @type {Field} */
    field: { key: "scope", label: "For", kind: choice, value: project ? "project" : "global", options: [["global", "Every project"], ...(project ? [["project", `Only ${project.name}`]] : [])], hint: project ? "" : "Choose a project above the list to make one only for it." },
    placed: (/** @type {string} */ scope) => /** @type {ProfileScope} */ (scope === "project" ? { kind: "project", project: project.id } : { kind: "everywhere" }),
    gone: (/** @type {Values} */ { scope }) => (scope === "project" && !isThere(v, project) ? GONE : ""),
  };
}

/** Where a profile is, as every command about it takes it. @param {ProfileRow} profile */
const at = ({ role, scope }) => ({ role, scope });
/** @param {ProfileRow} profile */
const projectOf = ({ scope }) => (scope.kind === "project" ? scope.project : undefined);
/** @param {ProfileRow} profile */
const titleOf = ({ title, role }) => title || role;
/** The subagent of that name in every project, if it is not archived. @param {Settings} v @param {string} role */
const isRole = (v, role) => Boolean(v.views.library?.profiles.some((one) => one.role === role && !one.archived && one.scope.kind === "everywhere"));

/** @param {Settings} v @param {Context} cx @param {string} template */
const askProfile = (v, cx, template = "blank") => {
  const { field, placed, gone } = placement(v);
  v.ask(cx, {
    title: "New subagent",
    submit: "Create",
    fields: [
      { key: "role", label: "Name", hint: NAMES },
      { key: "description", label: "What it is for", optional: true },
      { key: "template", label: "Start from", kind: choice, value: template, options: [["blank", "Nothing"], ...(v.templates?.templates ?? []).filter((one) => one.template !== "blank").map((one) => [one.template, one.title])] },
      field,
      ...harnessFields(),
    ],
    check: (values) => gone(values) || misnamed(values.role),
    run: ({ role, description, template, scope, ...values }) => ({
      type: "agent.profile.create", role, scope: placed(scope), ...(template !== "blank" && { template }), fields: { harnesses: orAll("harnesses", harnessesIn(values)), ...(description && { description }) },
    }),
  });
};

/** The head of a profile's file, matching `deckhand_files::parsers::frontmatter::split(..., BlankFirst::Rule)`. @param {string} text */
function headOf(text) {
  const raw = text.startsWith("\uFEFF") ? text.slice(1) : text;
  const nl = raw.indexOf("\n");
  if (nl < 0) return "";
  if (!/^---[ \t]*\r?$/.test(raw.slice(0, nl))) return "";
  const rest = raw.slice(nl + 1);
  if (/^[ \t\r]*$/.test(rest.split("\n", 1)[0])) return "";
  let at = nl + 1;
  for (const line of rest.match(/[^\n]*(?:\n|$)/g) ?? []) {
    if (!line) break;
    if (/^---[ \t]*\r?\n?$/.test(line)) return text.slice(0, text.length - raw.length + at + line.length);
    at += line.length;
  }
  return "";
}
/** The rules that are lists, and by which key each is asked. @type {["fallback_models" | "without_tools" | "skills" | "mcp_servers", string, string, string][]} */
const LISTS = [
  ["fallback_models", "When that model cannot be had", "Other models to try, in this order, with commas between.", ""],
  ["without_tools", "Never these tools", "", ""], ["skills", "Skills", "", ""], ["mcp_servers", "MCP servers", "", ""],
];

/** The rules that were changed, as the core takes them. @param {Values} values @param {(...keys: string[]) => boolean} changed @param {string} [here] @returns {ProfileFields} */
const rulesIn = (values, changed, here) => ({
  ...Object.fromEntries(["description", "mode", "model", "thinking"].filter((key) => changed(key)).map((key) => [key, values[key]])),
  ...Object.fromEntries(LISTS.filter(([key]) => changed(key)).map(([key]) => [key, listed(values[key])])),
  ...(changed("other_provider") && { other_provider: values.other_provider === "yes" }),
  ...(changed("tools") && { tools: orAll("tools", listed(values.tools)) }),
  ...(changed("every", "harnesses") && { harnesses: orAll("harnesses", harnessesIn(values)) }),
  ...(changed("access", "projects") && { projects: /** @type {ProfileFields["projects"]} */ (orAll("projects", projectsIn(values, here))) }),
});

/** Changes a profile's file as it is now: its prompt, under the head it has by then, and the rules. @param {Settings} v @param {Context} cx @param {ProfileRow} profile @param {(now: ProfileRow) => { title: string, fields: Field[], check?: (values: Values) => string }} make @param {() => string | undefined} [here] */
const changeProfile = (v, cx, profile, make, here) =>
  editFile(
    v, cx, { type: "agent.profile.list", edit: profile.role },
    (/** @type {Partial<AgentProfileListReply>} */ { profiles }) => profiles?.find((one) => one.role === profile.role && projectOf(one) === projectOf(profile) && !one.archived && one.text !== undefined),
    make,
    ({ text, hash }, values, changed) => {
      const fields = rulesIn(values, changed, here?.());
      const some = Object.keys(fields).length > 0;
      const head = headOf(text);
      const body = head && !head.endsWith("\n") && values.text ? `\n${values.text}` : values.text;
      return (some || changed("text")) && { type: "agent.profile.set", ...at(profile), ...(changed("text") && { text: head + body }), ...(some && { fields }), ...(hash && { hash }) };
    },
  );

/** @param {Settings} v @param {Context} cx @param {ProfileRow} profile */
const editProfile = (v, cx, profile) => {
  /** @type {{ id: string, name: string } | undefined} */
  let here;
  changeProfile(
    v, cx, profile,
    ({ text, fields: now }) => {
      here = hereOf(v);
      return {
        title: `Edit ${titleOf(profile)}`,
        fields: [
          { key: "description", label: "What it is for", value: now.description, optional: true },
          { key: "text", label: "Prompt", kind: "area", value: text.slice(headOf(text).length) },
          { key: "mode", label: "It may", kind: choice, value: now.mode ?? "", options: withOwn([["", "What its agent allows"], ["writer", "Write files"], ["read-only", "Only read"]], now.mode), optional: true },
          { key: "model", label: "Model", hint: "Empty is the one of the session that starts it.", value: now.model, optional: true },
          { key: "thinking", label: "Thinking", kind: choice, value: now.thinking ?? "", options: withOwn([["", "The model's own"], ...THINKING.map((level) => [level, titled(level)])], now.thinking), optional: true },
          { key: "other_provider", label: "Another provider's model", kind: choice, value: now.other_provider ? "yes" : "no", options: [["no", "Only the provider of the session that starts it"], ["yes", "Prefer another provider, for a second opinion"]] },
          ...harnessFields(named(now.harnesses, "harnesses")),
          ...(profile.scope.kind === "project" ? [] : projectFields(v, named(now.projects, "projects"), here)), // one that a project keeps is that project's alone
          { key: "tools", label: "Tools", hint: "With commas between. Empty is all of them.", value: joined(named(now.tools, "tools")), optional: true },
          ...LISTS.map(([key, label, hint]) => ({ key, label, hint, value: joined(now[key]), optional: true })),
        ],
        check: ({ access }) => (access === "here" && !isThere(v, here) ? GONE : ""),
      };
    },
    () => here?.id,
  );
};

/** Changes only a profile's model: one that an agent has, or the one it has now. @param {Settings} v @param {Context} cx @param {ProfileRow} profile */
const askProfileModel = (v, cx, profile) =>
  changeProfile(v, cx, profile, ({ fields: { model = "" } }) => {
    const models = [...new Set((v.views.tools?.harnesses ?? []).flatMap((one) => one.models ?? []))].map((one) => [one, one]);
    return { title: `${titleOf(profile)}'s model`, fields: [{ key: "model", label: "Model", kind: choice, value: model, options: withOwn([["", "The one of the session that starts it"], ...models], model), optional: true }] };
  });

/** @param {Settings} v @param {Context} cx @param {ProfileRow} profile */
const cloneProfile = (v, cx, profile) => {
  const { field, placed, gone } = placement(v);
  v.ask(cx, {
    title: `Copy ${titleOf(profile)}`,
    submit: "Copy",
    fields: [{ key: "role", label: "Name of the copy", hint: NAMES }, field],
    check: (values) => gone(values) || misnamed(values.role),
    run: ({ role, scope }) => ({ type: "agent.profile.clone", from: profile.role, from_scope: profile.scope, role, scope: placed(scope) }),
  });
};

/** Copies in a harness's own subagent, or all that Deckhand does not have: just those that were shown. @param {Settings} v @param {Context} cx @param {NativeRow} [native] */
const adoptProfile = (v, cx, native) => {
  const open = (/** @type {Context} */ cx, /** @type {NativeRow[]} */ fresh = []) => {
    const { field, placed, gone } = placement(v);
    const missingIn = (/** @type {NativeRow[]} */ list = []) => list.filter((one) => one.kind === "agent_profile" && !one.in_deckhand);
    const seal = (/** @type {NativeRow[]} */ list) => JSON.stringify(list.map(({ harness, name, path, can_archive }) => [harness, name, path, can_archive]));
    const all = missingIn(fresh);
    const [seen, slug] = [seal(all), native ? slugOf(native.path.split("/").pop()) : ""];
    if (!native && all.length === 0) return toast("There is none to copy", "warning");
    const isTaken = (/** @type {string} */ role) => Boolean(native) && ((native.in_deckhand && role === slug) || isRole(v, role));
    const taken = isTaken(slug);
    v.ask(cx, {
      title: native ? `Copy ${native.name} into Deckhand` : "Copy every subagent into Deckhand",
      description: !native ? `${plural(all.length, "subagent")}: ${joined(all.map(({ name }) => name))}. Those Deckhand has already are left out.` : taken ? "Deckhand has one of that name already. Give this one another name to keep both." : "Deckhand manages the copy and shares it with every agent.",
      submit: "Copy",
      fields: [
        ...(native ? [{ key: "role", label: "Name", hint: NAMES, value: taken ? another(slug) : slug }] : []),
        field,
        ...(native ? originalField(native.can_archive) : originalField(all.some((one) => one.can_archive), "The originals", "Archive them where possible (recommended)", "Leave them there")),
      ],
      ...barring((values) => gone(values) || (native ? misnamed(values.role, isTaken(values.role)) : settled(v) && seal(missingIn(v.views.library?.native)) === seen ? "" : "They are not as they were shown any more: close this, and look again.")),
      run: ({ role, scope, original }) => ({ type: "agent.profile.adopt", which: native ? { source: native.path } : { all: true }, scope: placed(scope), ...(native && { role }), archive_source: original === "archive" }),
      then: told("subagent", "copied"),
      refused: lookAgain,
    });
  };
  if (native) return open(cx);
  v.load(cx, { type: "agent.profile.list" }, (/** @type {Partial<AgentProfileListReply>} */ { native: fresh = [] }, cx) => open(cx, fresh));
};

/** All that is known of a subagent, and all that can be done with it. @param {Settings} v @param {ProfileRow} profile @param {string} id */
function profileDetails(v, profile, id) {
  const { fields, hash, path, builtin, customized, read_only, tokens } = profile;
  const [own, name] = [{ ...at(profile), ...(hash && { hash }) }, titleOf(profile)];
  const act = (/** @type {string} */ what, /** @type {string} */ label, /** @type {Command["type"]} */ type, /** @type {(cx: Context) => void} */ on, look = {}) => button(`${id}-${what}`, label, on, { ...look, disabled: !v.may(type) || (read_only && what !== "clone") });
  const ask = (/** @type {string} */ what, /** @type {string} */ label, /** @type {string} */ title, /** @type {string} */ message, /** @type {string} */ yes, /** @type {Command} */ command) => act(what, label, command.type, (cx) => v.confirm(cx, { title, message, label: yes, command }), quiet);
  const actions = profile.archived
    ? [
        act("restore", "Restore", "agent.profile.archive", (cx) => v.do(cx, { type: "agent.profile.archive", ...own, archived: false })),
        ask("purge", "Delete for good…", `Delete ${name} for good?`, "This cannot be undone.", "Delete", { type: "agent.profile.purge", ...at(profile) }),
      ]
    : [
        act("edit", "Edit…", "agent.profile.set", (cx) => editProfile(v, cx, profile)),
        act("model", "Change model…", "agent.profile.set", (cx) => askProfileModel(v, cx, profile)),
        act("clone", "Copy…", "agent.profile.clone", (cx) => cloneProfile(v, cx, profile)),
        builtin && customized && ask("reset", "Set it back…", `Set ${name} back?`, "Your prompt and rules are replaced by the ones this version of Deckhand comes with.", "Set it back", { type: "agent.profile.set", ...own, reset: true }),
        !builtin && ask("archive", "Archive…", `Archive ${name}?`, "No agent can use it any more. It stays in the list, and you can restore it.", "Archive", { type: "agent.profile.archive", ...own, archived: true }),
      ];
  return wide(
    note(facts(path, titled(fields.mode), fields.model && `Model: ${fields.model}`, fields.thinking && `Thinking: ${fields.thinking}`, ...reach(v, named(fields.harnesses, "harnesses"), named(fields.projects, "projects")), tokens > 0 && `About ${tokens} tokens`)),
    read_only && note("It can be read, and not changed here."),
    line(actions),
  );
}

/** @param {Settings} v @param {ProfileRow} profile */
function profileRows(v, profile) {
  const { role, builtin, customized, archived, fields } = profile;
  const project = projectOf(profile);
  const id = ["profile", project, archived && "archived", role].filter(Boolean).join(":");
  const open = v.unfolded === id;
  return [
    row(
      id,
      titleOf(profile),
      facts(project && (v.views.projects?.[project]?.name ?? "A project that is gone"), fields.description, fields.model && `Model: ${fields.model}`),
      beside(
        outdone(profile),
        pill(archived ? ["neutral", "Archived"] : project ? ["neutral", "Project"] : builtin ? (customized ? ["info", "You changed it"] : ["neutral", "Starting point"]) : ["neutral", "Yours"]),
        button(`${id}-more`, open ? "Less" : "More", (cx) => v.unfold(id, cx), quiet),
      ),
    ),
    open && profileDetails(v, profile, id),
  ];
}

/** The most each can be. */
const TIMES = /** @type {const} */ ({ stall_minutes: 1440, subagent_hours: 168 });

/** How long agents may take, edited in place: what was not read is only shown. @param {Settings} v @param {keyof typeof TIMES} name */
function time(v, name) {
  const now = valueOf(v.views.settings, name);
  const [state, { label, hint }] = [v.edits[name], described(name)];
  const save = (/** @type {string} */ text, /** @type {Context} */ cx) => {
    const value = Number(text.trim() || NaN);
    if (!v.may("setting.set")) return;
    if (Number.isInteger(value) && value >= 1 && value <= TIMES[name]) return v.do(cx, { type: "setting.set", setting: { name, value } });
    toast(`${label}: enter a whole number from 1 to ${TIMES[name]}.`, "danger");
    state.set_value(String(now)); // the row shows what was typed as if it were saved
  };
  return spot(name, wide(now !== undefined && v.may("setting.set") ? InlineEditRow.new(state).on_save((text, cx) => void save(text, cx)) : line(dim(label).flex_1().min_w_0(), dim(now === undefined ? (v.views.settings ? "Not available yet" : "Not read yet") : String(now))), note(hint)));
}

/** @param {Settings} v @param {Reading} now */
function subagents(v, now) {
  const { scoped } = now;
  const all = v.views.library?.profiles ?? [];
  const kept = all.filter((profile) => {
    const own = projectOf(profile);
    const projects = own ? [own] : named(profile.fields.projects, "projects");
    const review = Boolean(profile.shadowed_by?.some((one) => one.wins));
    return (!own || !scoped || own === scoped.id) && keeps(v, now, { name: `${profile.title ?? ""} ${profile.role} ${profile.fields.description ?? ""}`, path: profile.path, projects, harnesses: named(profile.fields.harnesses, "harnesses"), archived: Boolean(profile.archived), review });
  });
  const own = natives(v, "agent_profile");
  const found = numbered(own, ({ name, path, harness, also = [], project }) => keeps(v, now, { name, path, projects: project && [project], harnesses: [harness, ...also], native: true }));
  const { templates = [], error } = v.templates ?? {};
  const make = { disabled: !v.may("agent.profile.create") };
  return [
    group(
      "Subagents",
      "The roles an agent can hand work to.",
      kept.length === 0 && none(now, "None yet.", unread(v, all)),
      paged(v, "profiles", kept, (profile) => profileRows(v, profile)),
      spot("crew", spot("profile-new", row("profile-add-row", "New subagent", scoped ? `For ${scoped.name}, unless you say otherwise.` : "", button("profile-add", "Create…", (cx) => askProfile(v, cx), make)))),
    ),
    group("How long they may take", "", time(v, "stall_minutes"), time(v, "subagent_hours")),
    (templates.length > 0 || error) && group("Templates", "A prompt and rules to start from.", error && said(error, "danger"), templates.filter(({ template }) => template !== "blank").map(({ template, title, fields }) => row(`template-${template}`, title, fields.description, button(`template-${template}-use`, "Use…", (cx) => askProfile(v, cx, template), { ...quiet, ...make })))),
    found.length > 0 &&
      group(
        "In the agents' own folders",
        "Copy one into Deckhand to share it.",
        paged(v, "natives", found, ([native, i]) =>
          row(
            `native-${i}`,
            native.name,
            facts(harnessName(pageId(native.harness)), native.path),
            beside(native.in_deckhand && pill(["neutral", "Name is taken"]), button(`native-${i}-adopt`, native.in_deckhand ? "Copy under another name…" : "Copy into Deckhand…", (cx) => adoptProfile(v, cx, native), { disabled: !native.path || !v.may("agent.profile.adopt") })),
          ),
        ),
        own.some((native) => !native.in_deckhand) && row("native-all", "All of them", "", button("native-adopt-all", "Copy all…", (cx) => adoptProfile(v, cx), { disabled: !settled(v) || !v.may("agent.profile.adopt") })),
      ),
  ];
}

// ---- mods ----

/** @type {Record<PluginRow["state"], ["neutral" | "success" | "warning" | "danger", string]>} */
const MOD_STATE = {
  running: ["success", "On"],
  approved: ["neutral", "Off in plugin.toml"],
  waiting_for_review: ["warning", "Needs your approval"],
  changed: ["warning", "Changed outside Deckhand"],
  broken: ["danger", "Error"],
  disabled: ["neutral", "Off"],
  quarantined: ["danger", "Stopped after errors"],
  paused: ["warning", "Paused"],
};

/** What turns a mod on, when that takes an approval; "" when it does not. No panel can give one: the user does, in Deckhand's own prompt. @param {PluginRow} mod */
const approval = ({ state, asks_for }) =>
  state === "waiting_for_review" || asks_for ? "Deckhand asks you itself before this version runs." : state === "disabled" || state === "quarantined" ? "It runs again after you approve it in Deckhand's own prompt." : "";

/** The answer applies only to the candidate and approved version shown, as on the Mods page.
 * @param {Settings} v @param {Context} cx @param {PluginRow} mod @param {"disable" | "reject" | "revert"} action */
function askMod(v, cx, mod, action) {
  const { plugin, version } = mod;
  const name = mod.name || plugin;
  const label = titled(action);
  const revert = action === "revert";
  const effect = revert
    ? "The previous version replaces its files and the mod turns off. Its data stays as it is. Running it again requires your approval in Deckhand's own prompt."
    : action === "reject" ? "The mod won't run. Deckhand won't ask about it again. Its files stay where they are."
    : "The mod stops immediately, including its panes, actions and commands. Turning it back on requires your approval in Deckhand's own prompt.";
  v.confirm(cx, {
    title: `${label} ${name}?`,
    message: `${facts(`Mod: ${plugin}`, version && `Version ${version}`)}\n${effect}`,
    label,
    command: revert ? { type: "plugin.revert", plugin } : { type: "plugin.disable", which: { plugin } },
    check: () => {
      const now = v.views.plugins?.[plugin]?.about;
      const same = now && ["plugin", "package", "approved", "generation", "name", "version", "state", "can_revert", "archived"].every((key) => now[key] === mod[key])
        && JSON.stringify(now.asks_for) === JSON.stringify(mod.asks_for);
      return same ? "" : `${name} changed meanwhile. Look at it again.`;
    },
    then: revert ? undefined : (/** @type {Partial<import("../../lib/protocol.gen.js").PluginDisableReply>} */ { warnings = [] }) => warnings.forEach((one) => toast(one, "warning")),
  });
}

/** @param {Settings} v @param {PluginRow} mod */
function modRow(v, mod) {
  const { plugin, state, version } = mod;
  const [id, name, waits] = [`mod:${plugin}`, mod.name || plugin, approval(mod)];
  const uses = mod.asks_for ?? mod.capabilities;
  const reject = (state === "waiting_for_review" || mod.asks_for !== undefined) && !mod.approved;
  return row(
    id,
    name,
    facts(version, mod.description, uses.length > 0 && `May use: ${joined(uses)}`, waits, mod.last_error),
    line(
      pill(MOD_STATE[state] ?? ["neutral", titled(state)]),
      waits && button(`${id}-page`, "Show in Mods", () => (v.leave(), run("show_mods"))),
      !["disabled", "quarantined"].includes(state) && button(`${id}-off`, reject ? "Reject…" : "Turn off…", (cx) => askMod(v, cx, mod, reject ? "reject" : "disable"), { disabled: !v.may("plugin.disable") }),
      mod.can_revert && button(`${id}-revert`, "Go back a version…", (cx) => askMod(v, cx, mod, "revert"), { ...quiet, disabled: !v.may("plugin.revert") }),
    ),
  );
}

/** @param {Settings} v */
function mods(v) {
  const { plugins, settings } = v.views;
  // (another machine's are its own)
  const all = Object.values(plugins ?? {}).map(({ about }) => about).filter(({ plugin, archived }) => !archived && !plugin.includes("@")).toSorted((a, b) => (a.name || a.plugin).localeCompare(b.name || b.plugin));
  const paused = settings?.plugins_paused;
  const checked = (/** @type {Partial<import("../../lib/protocol.gen.js").PluginListReply>} */ { plugins = [] }, /** @type {Context} */ cx) => v.set(cx, { checked: facts(`${plugins.length} checked`, `${plugins.filter(({ state }) => state === "changed").length} changed outside Deckhand`) });
  return [
    group(
      "Mods",
      "Scripts that add to Deckhand. None runs before you approve it, and again after it changes. Deckhand asks for that itself, in a prompt no script can answer.",
      setting(v, "mods_enabled", { disabled: !v.may("plugin.set_enabled") }),
      setting(v, "mod_allow_hide_rows", { disabled: !v.may("plugin.allow_hide_rows") }),
      row("mods-paused", "Every mod", paused === undefined ? "Not read yet" : paused ? "Paused by you. Also after a restart; each stays approved." : "", button("mods-pause", paused ? "Resume" : "Pause", (cx) => v.do(cx, { type: "plugin.pause_all", paused: !paused }), { disabled: paused === undefined || !v.may("plugin.pause_all") })),
      row(
        "mods-care",
        "Reload and check",
        "A check finds mods that changed outside Deckhand.",
        line(
          button("mods-reload", "Reload all", (cx) => v.do(cx, { type: "plugin.reload", which: { all: true } }), { disabled: !v.may("plugin.reload") }),
          button("mods-check", "Check", (cx) => v.do(cx, { type: "plugin.check" }, checked), { disabled: !v.may("plugin.check") }),
        ),
      ),
      v.checked && said(v.checked),
    ),
    group("Installed", "", all.length === 0 && said(plugins ? "No mods installed." : "Not read yet"), all.map((mod) => modRow(v, mod))),
  ];
}

/** What stands for the changes of each tab, to say why none can be made. @type {(import("../../lib/protocol.gen.js").CommandName | "")[]} */
const CHANGES = ["skill.write", "", "agent.extension", "agent.profile.set", "plugin.disable", ""];

/** The bar over the lists: which project something is made, copied and checked for, and what the lists are cut down to. @param {Settings} v @param {Reading} now */
function bar(v, now) {
  const lists = v.tab < TABS.tools.indexOf("Mods"); // the setups are no tools: nothing sifts them
  return group(
    "",
    "",
    wide(
      line(
        !v.globalTools && [
          Text.new(lists ? "Create, copy and check for" : "Project").size("sm").ink("muted"),
          Select.new(v.scope).label(lists ? "The project to make, copy and check them for" : "Project for this setup").w(200).on_change((_, cx) => void v.turn(cx, {})),
        ],
        lists && filters(v),
        lists && now.filtered && button("tools-clear", "Clear filters", (cx) => clear(v, cx), quiet),
      ),
    ),
  );
}

/** @param {Settings} v */
export function tools(v) {
  const now = reading(v);
  const type = CHANGES[v.tab];
  const why = type && barred(v, type);
  return [
    v.tab !== TABS.tools.indexOf("Mods") && lead(bar(v, now)),
    why && note(why),
    [skills, mcp, plugins, subagents, mods, setups][v.tab](v, now),
  ];
}
