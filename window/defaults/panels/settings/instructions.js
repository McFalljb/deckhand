// Instructions: what agents read before anything else. One text for all, one for each harness besides it or in
// its place, and the project's own files; what a harness reads of these, in its order; and its own files that
// Deckhand could keep instead.

import { Badge, Card, Row, Stack, Text } from "deckhand-ui";
import { toast } from "deckhand";
import { openFile } from "./files.js";
import { HARNESSES, facts, harnessName, plural, titled } from "./model.js";
import { beside, button, columns, dim, group, line, note, pill, row, said, slim, spot, wide } from "./parts.js";

const HOW = [["inherit", "Only the shared ones"], ["append", "The shared ones, then its own"], ["replace", "Only its own"]];
/** How a harness's own layer goes with the shared one, in a word. @type {Record<string, ["neutral" | "info" | "warning", string]>} */
const MODES = { inherit: ["neutral", "Inherit"], append: ["info", "Append"], replace: ["warning", "Replace"] };

/** Opens the instructions as they are now: the file may have changed since it was last read. */
function editInstructions(v, cx, target) {
  v.load(cx, { type: "instructions_get" }, ({ global, harnesses }, cx) => {
    const own = target === "global" ? undefined : harnesses?.[target];
    v.ask(cx, {
      title: own ? `${harnessName(target)}'s own instructions` : "Shared instructions",
      description: own ? "What this agent reads besides the shared instructions, or in their place." : "What every agent reads at the start of a session.",
      submit: "Save",
      fields: [
        ...(own ? [{ key: "mode", label: "It reads", kind: /** @type {const} */ ("choice"), value: own.mode ?? "inherit", options: HOW }] : []),
        { key: "text", label: "Instructions", kind: "area", value: (own ? own.override_text : global?.text) ?? "", optional: true },
      ],
      warn: ({ mode, text }) => (mode === "replace" && text.trim() === "" ? `${harnessName(target)} then gets no shared rules and none of its own.` : ""),
      run: ({ mode, text }) => ({ type: "instructions_set", target, ...(own && { mode }), text, ...((own ? own.override_hash : global?.hash) && { expected_hash: own ? own.override_hash : global.hash }) }),
    });
  });
}

const LAYERS = { shared: "Shared by every agent", project: "The project's", harness_addition: "Its own, kept by Deckhand", native_unmanaged: "The agent's own file" };
const DELIVERY = { managed: "sent by Deckhand", native: "read by the agent itself", excluded: "not sent" };
/** @type {Record<string, ["success" | "warning" | "neutral", string]>} */
const WRITTEN = { fresh: ["success", "Written"], stale: ["warning", "Changed since written"] };

/** Whether a project is still the one on screen; says so when it is not: what was shown of it is then not to be acted on. */
function stillOn(v, { id }) {
  if (id === v.planTarget.id) return true;
  toast("Another project is on screen now: look at what its agents get first", "warning");
  return false;
}

/** Reads what an agent gets now in a project; the last one asked for is the one that is shown. `apply` writes the files of it too. */
function readPlan(v, cx, harness, { id, name } = v.planTarget, apply = false) {
  const own = (v.planGen += 1);
  v.do(cx, { type: "instruction_plan", project_id: id, harness, ...(apply && { apply }) }, ({ plans = [], targets = [], evidence_error }, cx) => {
    const failed = targets.find(({ status }) => status === "failed");
    if (apply) failed || evidence_error ? toast(evidence_error || failed.error || "The file could not be written", "danger") : toast("Written", "success");
    if (own === v.planGen) v.set(cx, { planned: { harness, id, name, plan: plans[0] ?? { layers: [], conflicts: [], managed_text: "" } } });
  });
}

/** Copies an agent's own file in, as `planned` shows it: the core first says where to, and is then held to what it read. */
const adoptInstructions = (v, cx, source_path, target, planned) =>
  stillOn(v, planned) &&
  v.load(cx, { type: "instructions_adopt", source_path, target }, (found, cx) => {
    if (!stillOn(v, planned)) return;
    const own = target !== "global";
    v.ask(cx, {
      title: own ? `Copy into ${harnessName(target)}'s own instructions` : "Copy into the shared instructions",
      description: facts(`From ${source_path} to ${found.dest_path}`, found.conflict && "This replaces what is there now", !found.can_archive && "The original stays: Deckhand cannot archive it"),
      submit: found.conflict ? "Replace and copy" : "Copy",
      fields: [
        ...(own ? [{ key: "mode", label: "It reads", kind: /** @type {const} */ ("choice"), value: "append", options: HOW.slice(1) }] : []),
        ...(found.can_archive ? [{ key: "original", label: "The original", kind: /** @type {const} */ ("choice"), value: "archive", options: [["archive", "Archive it (recommended)"], ["keep", "Leave it there"]] }] : []),
      ],
      run: ({ mode, original }) =>
        stillOn(v, planned)
          ? { type: "instructions_adopt", source_path, target, ...(own && { mode }), expected_digest: found.digest, archive_source: original === "archive", cleanup_symlinks: original === "archive" }
          : [],
      then: (_, cx) => v.planned && readPlan(v, cx, v.planned.harness, v.planned),
    });
  });

/** What an agent reads, in its order, and the files of its own that Deckhand could keep instead. */
function planRows(v, harness) {
  const { planned } = v;
  if (planned?.harness !== harness || planned.id !== v.planTarget.id) return [];
  const { plan, name } = planned;
  const written = (v.manages && v.plans.value?.find((one) => one.harness === harness)?.change_id) || 0;
  const native = plan.layers.filter(({ kind, digest, path }) => kind === "native_unmanaged" && digest && path);
  return [
    wide(
      note(`${harnessName(harness)}${name ? ` in ${name}` : ""} reads, in this order:`),
      plan.layers.map(({ kind, path, delivery, reason }, i) => note(facts(`${i + 1}. ${LAYERS[kind] ?? titled(kind)}`, path, `${DELIVERY[delivery] ?? delivery}${reason ? `: ${reason}` : ""}`))),
      plan.conflicts.map((text) => note(text, "warning")),
      plan.managed_text ? Text.new(plan.managed_text).size("sm").mono().wrap() : note("Deckhand sends no text."),
      line(
        WRITTEN[plan.evidence?.status] && pill(WRITTEN[plan.evidence.status]),
        written > 0 && button(`instructions-${harness}-undo`, "Undo last write", (cx) => stillOn(v, planned) && v.do(cx, { type: "ledger_undo", change_id: written }, (_, cx) => (toast("Undone", "success"), readPlan(v, cx, harness, planned))), { variant: "ghost" }),
        v.manages && button(`instructions-${harness}-write`, "Write its files", (cx) => stillOn(v, planned) && readPlan(v, cx, harness, planned, true)),
        button(`instructions-${harness}-hide`, "Hide", (cx) => v.set(cx, { planned: null, planGen: v.planGen + 1 }), { variant: "ghost" }),
      ),
    ),
    v.manages &&
      native.map(({ path }, i) =>
        row(
          `instructions-native-${i}`,
          path.split("/").pop(),
          path,
          beside(
            button(`instructions-native-${i}-global`, "Copy into shared…", (cx) => adoptInstructions(v, cx, path, "global", planned)),
            button(`instructions-native-${i}-own`, "Copy into its own…", (cx) => adoptInstructions(v, cx, path, harness, planned), { variant: "ghost" }),
          ),
        ),
      ),
  ];
}

/** Whether a harness is told to read only its own instructions, and has none. */
const isBare = (v, harness, mode) => mode === "replace" && (v.plans.value ?? []).some((one) => one.harness === harness && !one.layers?.some(({ kind, bytes }) => kind === "harness_addition" && bytes > 0));

const modeOf = (v, harness) => v.s.harnesses?.find((one) => one.id === harness)?.instruction_mode ?? "inherit";

/** What a harness adds to the shared ones, on a line, and the way to change it. */
function layer(v, harness) {
  const mode = modeOf(v, harness);
  const [tone, word] = MODES[mode] ?? ["neutral", titled(mode)];
  return slim(
    `instructions-${harness}`,
    harnessName(harness),
    dim(HOW.find(([own]) => own === mode)?.[1] ?? ""),
    isBare(v, harness, mode) && pill(["warning", "Gets no rules"]),
    Badge.new(word).tone(tone),
    button(`instructions-${harness}-edit`, "Edit…", (cx) => editInstructions(v, cx, harness), { variant: "ghost" }),
  );
}

/** The layers in the order they are read, and what each has now. */
function pipeline(v) {
  const own = Object.keys(HARNESSES).filter((harness) => modeOf(v, harness) !== "inherit").length;
  const files = v.planTarget.id > 0 ? (v.files.value ?? []).filter(({ present }) => present) : [];
  const steps = [
    ["Shared", "Used unless replaced"],
    ["Harness", own > 0 ? `${plural(own, "agent")} ${own === 1 ? "has its" : "have their"} own` : "None has its own"],
    ["Project", files.length > 0 ? files.map(({ name }) => name).join(", ") : v.planTarget.id > 0 ? "No files yet" : "No project on screen"],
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

/** What an agent ends up with, once one is asked for. */
const preview = (v) =>
  group(
    "Preview effective instructions",
    v.planTarget.id > 0 ? `All of it together, as an agent gets it in ${v.planTarget.name}.` : "All of it together, as an agent gets it.",
    spot(
      "instructions-order",
      wide(line(Object.entries(HARNESSES).map(([harness, { name, icon }]) => button(`instructions-${harness}-plan`, name, (cx) => readPlan(v, cx, harness), { icon, variant: v.planned?.harness === harness ? "subtle" : "secondary" })))),
    ),
    Object.keys(HARNESSES).map((harness) => planRows(v, harness)),
  );

/** The project's own files, which the agents find there by themselves. */
export function projectFiles(v, id, step = "") {
  const { id: here, name, workspace } = v.planTarget;
  // of a project that is not on screen the core does not say which are there: one that is not is made if the user says so
  if (here !== v.current.id) {
    const open = (file) => button(`project-file-${file}-open`, file, (cx) => openFile(v, cx, `${workspace}/${file}`, true));
    return group(`${step}Files in ${name}`, "Kept in the project's folder, for everyone who works in it.", spot(id, wide(line(["AGENTS.md", "CLAUDE.md"].map(open)))));
  }
  const files = here > 0 ? (v.files.value ?? []) : [];
  return group(
    `${step}${here > 0 ? `Files in ${name}` : "The project's files"}`,
    "Kept in the project's folder, for everyone who works in it.",
    files.length === 0 && spot(id, said(here > 0 ? "Its files can be opened only at the Mac that Deckhand runs on." : "Open a session of a project to see its AGENTS.md and CLAUDE.md.")),
    files.map(({ name, present, path, dirty, reason }, i) => {
      const one = row(
        `project-file-${i}`,
        name,
        reason ?? path,
        beside(
          dirty && pill(["warning", "Unsaved"]),
          button(`project-file-${i}-open`, present ? "Edit" : "Create", (cx) => (present ? openFile(v, cx, path, true) : v.do(cx, { type: "create_file", path }, (_, cx) => openFile(v, cx, path))), { disabled: !path }),
        ),
      );
      return i === 0 ? spot(id, one) : one;
    }),
  );
}

export const instructions = (v) => [
  pipeline(v),
  group("1. Shared with every agent", "", row("instructions-global", "Shared instructions", "Read first. Kept by Deckhand, and sent to each agent as it takes them.", button("instructions-global-edit", "Edit…", (cx) => editInstructions(v, cx, "global")))),
  group("2. Each agent's own", "What it reads besides the shared ones, or in their place.", Object.keys(HARNESSES).map((harness, i) => (i === 0 ? spot("instructions-own", layer(v, harness)) : layer(v, harness)))),
  projectFiles(v, "instructions-project", "3. "),
  preview(v),
];
