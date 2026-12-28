// Instructions: what agents read before anything else. One text for all, one for each harness besides it or in
// its place, and the project's own files; what a harness reads of these, in its order; and its own files that
// Deckhand could keep instead.

import { Badge, Card, Row, Stack, Text } from "deckhand-ui";
import { toast } from "deckhand";
import { openFile } from "./files.js";
import { pageId } from "./harnesses.js";
import { HARNESSES, barred, coreId, facts, harnessName, held, plural, titled, when, whyNot } from "./model.js";
import { beside, button, columns, dim, group, line, note, pill, row, said, slim, spot, wide } from "./parts.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {import("../../lib/protocol.gen.js").InstructionMode} InstructionMode */
/** @typedef {import("../../lib/protocol.gen.js").InstructionRow} InstructionRow */
/** @typedef {import("../../lib/protocol.gen.js").InstructionTarget} InstructionTarget */
/** @typedef {import("../../lib/protocol.gen.js").Place} Place */
/** What was read for an agent, and the project it is of. @typedef {Settings["planned"]} Planned */

const HOW = [["inherit", "Only the shared ones"], ["append", "The shared ones, then its own"], ["replace", "Only its own"]];
/** How a harness's own layer goes with the shared one, in a word. @type {Record<string, ["neutral" | "info" | "warning", string]>} */
const MODES = { inherit: ["neutral", "Inherit"], append: ["info", "Append"], replace: ["warning", "Replace"] };
const WARNINGS = { cut_off: "Too long: its end never reaches the agent.", too_long: "Longer than what this agent is known to take.", said_twice: "The agent's own file may say the same again." };
/** How much of a text is said beside a form. */
const EXCERPT = 300;
const quiet = /** @type {const} */ ({ variant: "ghost" });

/** Whose text it is: every harness's (`global`), or one's. @param {string} id @returns {InstructionTarget} */
const targetOf = (id) => (id === "global" ? { kind: "everyone" } : { kind: "harness", harness: coreId(id) });
/** @param {InstructionRow[] | undefined} files @param {string} id */
const fileOf = (files, id) => files?.find(({ target }) => (target.kind === "everyone" ? id === "global" : target.harness === coreId(id)));

/** Opens the instructions as they are now: the file may have changed since it was last read, and may again before they are saved. @param {Settings} v @param {Context} cx @param {string} id */
function editInstructions(v, cx, id) {
  v.load(cx, { type: "library.instructions" }, (/** @type {Partial<import("../../lib/protocol.gen.js").InstructionsReply>} */ { files }, cx) => {
    const own = id !== "global";
    let base = fileOf(files, id);
    if (!base) return toast("These instructions could not be read", "danger");
    let moved = false;
    let reloading = false;
    v.ask(cx, {
      title: own ? `${harnessName(id)}'s own instructions` : "Shared instructions",
      description: own ? "What this agent reads besides the shared instructions, or in their place." : "What every agent reads at the start of a session.",
      submit: "Save",
      fields: [
        ...(own ? [{ key: "mode", label: "It reads", kind: /** @type {const} */ ("choice"), value: base.mode, options: HOW }] : []),
        { key: "text", label: "Instructions", kind: "area", value: base.text, optional: true },
      ],
      check: () => (reloading ? "Reading what is there now…" : ""),
      warn: ({ mode, text }) =>
        moved
          ? `It was changed meanwhile. Saving replaces what is there now: “${base.text.slice(0, EXCERPT)}${base.text.length > EXCERPT ? "…" : ""}”`
          : mode === "replace" && text.trim() === "" ? `${harnessName(id)} then gets no shared rules and none of its own.` : "",
      run: ({ mode, text }) => ({ type: "library.instructions_set", harness: targetOf(id), text, ...(own && mode !== base.mode && { mode: /** @type {InstructionMode} */ (mode) }), ...(base.hash && { hash: base.hash }) }),
      saved: (_, /** @type {Partial<import("../../lib/protocol.gen.js").InstructionReply>} */ reply) => {
        if ("path" in reply) base = { ...base, hash: reply.hash, mode: reply.mode ?? base.mode };
        moved = false;
      },
      // what was typed stays, and is saved over the other one only by a second press, once that was read
      refused: (ended, cx) => {
        if (ended.end !== "refused" || ended.refusal.code !== "stale") return "";
        const { form } = v;
        reloading = true;
        v.load(
          cx,
          { type: "library.instructions" },
          (/** @type {typeof v.instructions} */ { files }, cx) => {
            if (v.form !== form) return;
            reloading = false;
            const fresh = fileOf(files, id);
            if (!fresh) return v.set(cx, { problem: "These instructions could not be read." });
            [base, moved] = [fresh, true];
            v.set(cx, { problem: "" });
          },
          (ended, cx) => {
            if (v.form !== form) return true;
            reloading = false;
            v.set(cx, { problem: whyNot(ended) || "These instructions could not be read." });
            return true;
          },
        );
        return "It was changed meanwhile, so nothing was saved. Reading what is there now…";
      },
    });
  });
}

const LAYERS = { shared: "Shared by every agent", project: "The project's", harness: "Its own, kept by Deckhand", native: "The agent's own file" };
const DELIVERY = { managed: "sent by Deckhand", native: "read by the agent itself", excluded: "not sent" };

/** Whether a project is still the one on screen; says so when it is not: what was shown of it is then not to be acted on. @param {Settings} v @param {Planned} planned */
function stillOn(v, { id }) {
  if (id === v.planTarget.id) return true;
  toast("Another project is on screen now: look at what its agents get first", "warning");
  return false;
}

/** The project that what an agent gets is read for; none for Chats, and where none is on screen. @param {Settings} v @returns {import("../../lib/protocol.gen.js").ProjectId | undefined} */
const projectOf = (v) => v.projectOf(v.planTarget.id)?.id;

/** Reads what an agent gets now in a project; the last one asked for is the one that is shown. `apply` writes the files of it too. @param {Settings} v @param {Context} cx @param {string} harness */
function readPlan(v, cx, harness, apply = false) {
  const own = (v.planGen += 1);
  const { id, name } = v.planTarget;
  const project = projectOf(v);
  const label = project ? name : "";
  const which = { harness: coreId(harness) };
  v.do(
    cx,
    apply ? { type: "library.instruction_apply", which, place: project ? { project } : { default: true } } : { type: "library.instruction_plan", ...which, ...(project && { project }) },
    (/** @type {Partial<import("../../lib/protocol.gen.js").InstructionPlanReply>} */ { plans = [] }, cx) => {
      const plan = plans.find((one) => one.harness === which.harness);
      if (apply) plan && !plan.failed ? toast("Written", "success") : toast(plan?.failed ?? "The file could not be written", "danger");
      if (own === v.planGen) v.set(cx, { planned: plan ? { harness, id: /** @type {string | 0} */ (id), name: label, plan } : null });
    },
  );
}

/** Copies an agent's own file in, as `planned` shows it: the core first says where to, and is then held to what it read. @param {Settings} v @param {Context} cx @param {string} source @param {string} id @param {Planned} planned */
const adoptInstructions = (v, cx, source, id, planned) =>
  stillOn(v, planned) &&
  v.load(cx, { type: "library.instructions_adopt", source, harness: targetOf(id) }, (/** @type {Partial<import("../../lib/protocol.gen.js").AdoptReply>} */ { items: [found] = [], digest }, cx) => {
    if (!stillOn(v, planned)) return;
    const why = found?.failed ?? found?.skipped;
    if (!found || why) return toast(why ?? "There is nothing to copy", "warning");
    const own = id !== "global";
    const there = Boolean(fileOf(v.instructions?.files, id)?.text.trim());
    v.ask(cx, {
      title: own ? `Copy into ${harnessName(id)}'s own instructions` : "Copy into the shared instructions",
      description: facts(`From ${found.source} to ${found.to}`, there && "This replaces what is there now", !found.can_archive && "The original stays: Deckhand cannot archive it"),
      submit: there ? "Replace and copy" : "Copy",
      fields: [
        ...(own ? [{ key: "mode", label: "It reads", kind: /** @type {const} */ ("choice"), value: "append", options: HOW.slice(1) }] : []),
        ...(found.can_archive ? [{ key: "original", label: "The original", kind: /** @type {const} */ ("choice"), value: "archive", options: [["archive", "Archive it (recommended)"], ["keep", "Leave it there"]] }] : []),
      ],
      run: ({ mode, original }) =>
        stillOn(v, planned)
          ? { type: "library.instructions_adopt", source, harness: targetOf(id), ...(own && { mode: /** @type {InstructionMode} */ (mode) }), digest, archive_source: original === "archive", links_too: original === "archive" }
          : [],
      then: (/** @type {Partial<import("../../lib/protocol.gen.js").AdoptReply>} */ { items: [done] = [] }, cx) => {
        if (done?.failed) toast(done.failed, "danger");
        if (v.planned) readPlan(v, cx, v.planned.harness);
      },
    });
  });

/** Takes back what was last written for an agent. @param {Settings} v @param {Context} cx @param {string} harness @param {import("../../lib/protocol.gen.js").ChangeId} change */
const undoWrite = (v, cx, harness, change) =>
  v.do(cx, { type: "ledger.undo", what: { kind: "change", change } }, (/** @type {Partial<import("../../lib/protocol.gen.js").UndoReply>} */ { undone }, cx) => {
    undone?.length === 0 ? toast("Nothing was undone: it was changed again since.", "warning") : toast("Undone", "success");
    readPlan(v, cx, harness);
  });

/** What an agent reads, in its order, and the files of its own that Deckhand could keep instead. @param {Settings} v @param {string} harness */
function planRows(v, harness) {
  const { planned } = v;
  if (planned?.harness !== harness || planned.id !== v.planTarget.id) return [];
  const { plan, name } = planned;
  const native = plan.layers.filter(({ kind, hash, path }) => kind === "native" && hash && path);
  const can = v.may("library.instructions_adopt");
  return [
    wide(
      note(`${harnessName(harness)}${name ? ` in ${name}` : ""} reads, in this order:`),
      plan.layers.map(({ kind, path, delivery, reason }, i) => note(facts(`${i + 1}. ${LAYERS[kind] ?? titled(kind)}`, path, `${DELIVERY[delivery] ?? delivery}${reason ? `: ${reason}` : ""}`))),
      plan.conflicts.map((text) => note(text, "warning")),
      plan.text ? Text.new(plan.text).size("sm").mono().wrap() : note("Deckhand sends no text."),
      plan.failed && note(plan.failed, "danger"),
      line(
        plan.up_to_date ? pill(["success", "Written"]) : plan.written && [pill(["warning", "Changed since written"]), plan.stale && note(plan.stale)],
        plan.change && button(`instructions-${harness}-undo`, "Undo last write", (cx) => stillOn(v, planned) && undoWrite(v, cx, harness, plan.change), { ...quiet, disabled: !v.may("ledger.undo") }),
        button(`instructions-${harness}-write`, "Write its files", (cx) => stillOn(v, planned) && readPlan(v, cx, harness, true), { disabled: !v.may("library.instruction_apply") }),
        button(`instructions-${harness}-hide`, "Hide", (cx) => v.set(cx, { planned: null, planGen: v.planGen + 1 }), quiet),
      ),
    ),
    native.map(({ path }, i) =>
      row(
        `instructions-native-${i}`,
        path.split("/").pop(),
        path,
        beside(
          button(`instructions-native-${i}-global`, "Copy into shared…", (cx) => adoptInstructions(v, cx, path, "global", planned), { disabled: !can }),
          button(`instructions-native-${i}-own`, "Copy into its own…", (cx) => adoptInstructions(v, cx, path, harness, planned), { ...quiet, disabled: !can }),
        ),
      ),
    ),
  ];
}

/** Why it is not known what the instructions are; "" when it is. @param {Settings} v */
const unread = ({ instructions, views }) => (instructions?.error ? "Could not be read" : instructions?.files ? "" : views.offline ? "Not read yet" : "Reading them…");

/** The button that opens a text, when it can be changed. @param {Settings} v @param {string} id */
const editButton = (v, id) => button(`instructions-${id}-edit`, "Edit…", (cx) => editInstructions(v, cx, id), { variant: id === "global" ? "secondary" : "ghost", disabled: !v.may("library.instructions_set") || fileOf(v.instructions?.files, id)?.read_only !== false });

/** What the core says of a text besides it. @param {InstructionRow | undefined} file */
const remarks = (file) => (file ? [file.note, ...file.warnings.map((one) => WARNINGS[one] ?? titled(one))] : []).filter(Boolean);

/** What a harness adds to the shared ones, on a line, and the way to change it. @param {Settings} v @param {string} harness */
function layer(v, harness) {
  const file = fileOf(v.instructions?.files, harness);
  const [tone, word] = MODES[file?.mode] ?? ["neutral", "Not known"];
  const all = remarks(file);
  return [
    slim(
      `instructions-${harness}`,
      harnessName(harness),
      dim(file ? HOW.find(([own]) => own === file.mode)?.[1] ?? "" : unread(v) || "Not available yet"),
      file?.mode === "replace" && file.text.trim() === "" && pill(["warning", "Gets no rules"]),
      Badge.new(word).tone(tone),
      editButton(v, harness),
    ),
    all.length > 0 && wide(all.map((text) => note(text, "warning"))),
  ];
}

/** The project's own files the core tells of, when they are those of the project that is shown. @param {Settings} v */
function filesOf({ views: { tools }, planTarget }) {
  return tools && "project" in tools.place && tools.place.project === planTarget.id ? tools.instruction_files : undefined;
}

/** The layers in the order they are read, and what each has now. @param {Settings} v */
function pipeline(v) {
  const files = v.instructions?.files;
  const own = files?.filter(({ target, mode }) => target.kind === "harness" && mode !== "inherit").length;
  const there = filesOf(v)?.filter((file) => file.there).map(({ name }) => name);
  const steps = [
    ["Shared", "Used unless replaced"],
    ["Harness", !files ? unread(v) : own > 0 ? `${plural(own, "agent")} ${own === 1 ? "has its" : "have their"} own` : "None has its own"],
    ["Project", !projectOf(v) ? "No project on screen" : !there ? "Not read yet" : there.join(", ") || "No files yet"],
  ];
  return Card.new().child(
    columns(192, steps.map(([name, about], i) =>
      Row.new().spacing("sm")
        .child(Badge.new(String(i + 1)).tone("accent"))
        .child(Stack.new().flex_1().min_w_0().when(v.compact, (it) => it.flex_row().spacing("sm"))
          .child(Text.new(name).weight("medium").when(v.compact, (it) => it.w(68).flex_none()))
          .child(dim(about).wrap().min_w_0())),
    )),
  );
}

/** What an agent ends up with, once one is asked for. @param {Settings} v */
const preview = (v) =>
  group(
    "Preview effective instructions",
    projectOf(v) ? `All of it together, as an agent gets it in ${v.planTarget.name}.` : "All of it together, as an agent gets it.",
    spot(
      "instructions-order",
      wide(line(Object.entries(HARNESSES).map(([harness, { name, icon }]) => button(`instructions-${harness}-plan`, name, (cx) => readPlan(v, cx, harness), { icon, variant: v.planned?.harness === harness ? "subtle" : "secondary", disabled: !v.may("library.instruction_plan") })))),
    ),
    Object.keys(HARNESSES).map((harness) => planRows(v, harness)),
  );

/** The agents' own files that were put away when they were copied in, to bring one back. @param {Settings} v */
function putAway(v) {
  const { backups = [], error } = v.adoptions ?? {};
  const all = backups.filter(({ kind, archived, restored }) => kind === "instructions" && archived && !restored);
  if (!error && all.length === 0) return null;
  return group(
    "Archived originals",
    "The agents' own files that were put away when they were copied in.",
    error && said(error, "danger"),
    all.map(({ backup, name, source, harness, at }, i) =>
      row(
        `instructions-backup-${i}`,
        name,
        facts(harness && harnessName(pageId(harness)), source, when(at / 1000)),
        beside(
          button(`instructions-backup-${i}-restore`, "Restore", (cx) => v.do(cx, { type: "library.adoption_restore", backup }), { disabled: !v.may("library.adoption_restore") }),
          button(`instructions-backup-${i}-purge`, "Delete for good…", (cx) => v.confirm(cx, { title: "Delete this copy for good?", message: `${source ?? name} can then not come back.`, label: "Delete", command: { type: "library.adoption_purge", backup } }), { ...quiet, disabled: !v.may("library.adoption_purge") }),
        ),
      ),
    ),
  );
}

/** The project's own files, which the agents find there by themselves. @param {Settings} v @param {string} id */
export function projectFiles(v, id, step = "") {
  const { id: here, name, workspace } = v.planTarget;
  const [title, about] = [`${step}${here ? `Files in ${name}` : "The project's files"}`, "Kept in the project's folder, for everyone who works in it."];
  if (!v.projectOf(here)) return group(title, about, spot(id, said(!v.views.projects ? "Not read yet" : typeof here === "string" && here.includes("@") ? "Its files can be opened only at the Mac that Deckhand runs on." : "Open a session of a project to see its AGENTS.md and CLAUDE.md.")));
  const files = filesOf(v);
  // of a project that is not on screen the core does not say which are there: one that is not is made if the user says so
  if (!files) {
    const open = (/** @type {string} */ file) => button(`project-file-${file}-open`, file, (cx) => openFile(v, cx, `${workspace}/${file}`, true), { disabled: held(v) || !v.may("file.open") });
    return group(title, about, spot(id, wide(line(["AGENTS.md", "CLAUDE.md"].map(open)))));
  }
  const unsaved = (/** @type {string} */ path) => Object.values(v.views.docs ?? {}).some((doc) => doc.path === path && doc.saved !== doc.rev);
  return group(
    title,
    about,
    files.length === 0 && spot(id, said("None")),
    files.map(({ name, there, path, why_not }, i) => {
      const make = (/** @type {Context} */ cx) => v.do(cx, { type: "file.create", path }, (_, cx) => openFile(v, cx, path));
      const one = row(
        `project-file-${i}`,
        name,
        why_not ?? path,
        beside(path && unsaved(path) && pill(["warning", "Unsaved"]), button(`project-file-${i}-open`, there ? "Edit" : "Create", (cx) => (there ? openFile(v, cx, path, true) : make(cx)), { disabled: !path || Boolean(why_not) || held(v) || !v.may(there ? "file.open" : "file.create") })),
      );
      return i === 0 ? spot(id, one) : one;
    }),
  );
}

/** @param {Settings} v */
export function instructions(v) {
  const shared = fileOf(v.instructions?.files, "global");
  const why = barred(v, "library.instructions_set", "Instructions");
  return [
    pipeline(v),
    why && note(why),
    v.instructions?.error && note(v.instructions.error, "danger"),
    group(
      "1. Shared with every agent",
      "",
      row("instructions-global", "Shared instructions", facts(!shared && (unread(v) || "Not available yet"), "Read first. Kept by Deckhand, and sent to each agent as it takes them."), editButton(v, "global")),
      remarks(shared).length > 0 && wide(remarks(shared).map((text) => note(text, "warning"))),
    ),
    group("2. Each agent's own", "What it reads besides the shared ones, or in their place.", Object.keys(HARNESSES).map((harness, i) => (i === 0 ? spot("instructions-own", Stack.new().children(layer(v, harness).flat().filter(Boolean))) : layer(v, harness)))),
    projectFiles(v, "instructions-project", "3. "),
    preview(v),
    putAway(v),
  ];
}
