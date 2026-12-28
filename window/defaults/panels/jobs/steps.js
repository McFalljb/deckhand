// The steps of a job's note: `## Script`, `## Prompt`, `## Follow-up` and `## Handoff`, each with a name
// or none. They run from top to bottom. The core has the last word (crates/deckhand-core/src/jobs/form.rs
// and note.rs): what is here finds, checks and writes them as it does.

/** @typedef {"script" | "prompt" | "follow-up" | "handoff"} Kind */
/** `from`: which step of its note it is, from 1; 0 for a new one. `was`: the text it began with. @typedef {{ kind: Kind, name: string, text: string, from: number, was: string }} Step */

/** In the order an old note runs them, wherever they are written. @type {Kind[]} */
export const KINDS = ["script", "prompt", "follow-up", "handoff"];
/** @type {Record<Kind, string>} */
export const TITLES = { script: "Script", prompt: "Prompt", "follow-up": "Follow-up", handoff: "Handoff" };
export const STEPS_MAX = 12;

const NAME = /^(?!\d+$)[A-Za-z0-9_-]{1,32}$/;
/** What a prompt can say besides a step's name: no step may be called that. */
const TAKEN = ["prev", "out", "script_output", "key", "folder", "title", "item_file"];

// ---- reading ----

// The core's idea of a space: not JavaScript's.
const SPACE = /[^\S\uFEFF]|\x85/;
export function trim(text) {
  let [from, to] = [0, text.length];
  while (from < to && SPACE.test(text[from])) from++;
  while (to > from && SPACE.test(text[to - 1])) to--;
  return text.slice(from, to);
}
/** One letter for one letter, as Odin has it: İ is an i. */
const lower = (text) => text.replace(/\u0130/g, "i").toLowerCase();
const bare = (line) => line.replace(/\r+$/, "");

/** What a line starts: a step, `"recent"` for the runs Deckhand writes, or nothing. @returns {{ kind: Kind, name: string, check: boolean } | "recent" | null} */
function starts(line) {
  if (!line.startsWith("## ")) return null;
  const said = trim(line.slice(3));
  if (lower(said).replace(/\u017f/g, "s") === "recent runs") return "recent";
  const at = said.indexOf(":");
  const word = lower(trim(at < 0 ? said : said.slice(0, at)));
  const name = at < 0 ? "" : trim(said.slice(at + 1));
  const kind = word === "check" ? "script" : KINDS.find((one) => one === word);
  return kind && (at < 0 || NAME.test(name)) ? { kind, name, check: word === "check" } : null;
}

/** The command in a Script's section: what is between its first two fence lines. */
function fenced(lines) {
  const [open, close] = fences(lines);
  return close < 0 ? "" : trim(lines.slice(open + 1, close).join("\n"));
}
function fences(lines) {
  const open = lines.findIndex((line) => trim(line).startsWith("```"));
  return [open, open < 0 ? -1 : lines.findIndex((line, i) => i > open && trim(line).startsWith("```"))];
}

/** Where the steps are in the lines of a note's body; `between`: the runs are written between two of them. */
export function find(lines) {
  /** @type {{ kind: Kind, name: string, check: boolean, head: number, end: number, text: string }[]} */
  const steps = [];
  let [open, recent, between] = [false, -1, false];
  lines.forEach((line, i) => {
    const what = starts(line);
    if (!what) return;
    if (open) steps[steps.length - 1].end = i;
    open = what !== "recent";
    if (what === "recent") recent = recent < 0 ? i : recent;
    else {
      between ||= recent >= 0 && steps.length > 0;
      steps.push({ ...what, head: i, end: lines.length, text: "" });
    }
  });
  for (const step of steps) {
    const inside = lines.slice(step.head + 1, step.end).map(bare);
    step.text = step.kind === "script" ? fenced(inside) : trim(inside.join("\n"));
  }
  return { steps, between, recent };
}

/** Whether they run as jobs did before steps had an order: Script, Prompt, Handoff, wherever they are written. */
export const isOld = (steps) => KINDS.every((kind) => steps.filter((step) => step.kind === kind).length <= (kind === "follow-up" ? 0 : 1)) && steps.every((step) => !trim(step.name));

/** Why the steps of a note's body cannot be listed, "" when they can. */
export function unlistable(lines) {
  const { steps, between } = find(lines);
  if (steps.filter(({ kind }) => kind === "handoff").length > 1) return "The note has two Handoffs. Edit it as a note.";
  if (steps.some(({ check }) => check) && steps.some(({ kind, check }) => kind === "script" && !check)) return "The note has a ## Script and a ## Check. Edit it as a note.";
  if (steps.length > STEPS_MAX) return `The note has ${steps.length} steps, more than ${STEPS_MAX}. Edit it as a note.`;
  return between && !isOld(steps) ? "The note has its Recent runs between its steps. Edit it as a note." : "";
}

/** The steps of a note's body, in the order they run. @returns {Step[]} */
export function readSteps(lines) {
  const { steps: found } = find(lines);
  const old = isOld(found);
  const steps = found.map(({ kind, name, text }, i) => ({ kind, name, text, from: i + 1, was: text }));
  // an empty Prompt or Handoff of an old note is none
  return old ? steps.filter(({ kind, text }) => text || kind === "script").sort((a, b) => KINDS.indexOf(a.kind) - KINDS.indexOf(b.kind)) : steps;
}

// ---- checking ----

/**
 * Whether a step's text would end it and start another: a script under such a line would run, whatever the
 * job's access. More than the core's own are refused, however they are indented, spelled or broken.
 */
const holdsHeading = (text) =>
  [...text.split("\n"), ...text.split(/\r\n?|\n/)].some((line) => {
    const said = line.trim();
    return said.startsWith("##") && !!starts(said.replace(/^##[\s\x85]+/, "## ").replace(/\u212a/gi, "k").replace(/\u017f/gi, "s"));
  });

/** The first `{name}` of a prompt that is of itself or of a step under it: that output is not there yet. */
function ahead(steps, i) {
  if (steps[i].kind === "script") return "";
  const later = new Map(steps.slice(i).map((step, n) => [lower(trim(step.name)), i + n + 1]).filter(([name]) => name));
  const said = later.size > 0 ? [...steps[i].text.matchAll(/\{(?=([^}]*)\})/g)].find(([, name]) => later.has(lower(name))) : undefined;
  return said ? `{${said[1]}} is the output of step ${later.get(lower(said[1]))}, which has not run by then.` : "";
}

/** Whether an old note's steps are in another order than they run in. */
const outOfOrder = (steps) => isOld(steps) && steps.some(({ kind }, i) => i > 0 && KINDS.indexOf(kind) < KINDS.indexOf(steps[i - 1].kind));

/** What is wrong with where step `i` is. */
function misplaced(steps, i) {
  const { kind } = steps[i];
  if (kind === "follow-up" && !steps.slice(0, i).some((step) => step.kind === "prompt")) return "A Follow-up goes on with a Prompt. Put one above it.";
  if (kind !== "handoff") return "";
  if (steps.findIndex((step) => step.kind === "handoff") < i) return "A job has one Handoff.";
  return i < steps.length - 1 ? "The Handoff has to be the last step." : "";
}

/**
 * What keeps the steps from being saved: which one it is about (-1 for none), whether its name, its text
 * or its place is wrong, and why.
 * @param {Step[]} steps
 * @returns {{ at: number, part: "name" | "text" | "place", why: string }[]}
 */
export function stepErrors(steps) {
  if (steps.length === 0) return [{ at: -1, part: "place", why: "Add a step: a job needs a Prompt or a Script." }];
  const old = isOld(steps);
  const names = steps.map(({ name }) => lower(trim(name)));
  /** @type {ReturnType<typeof stepErrors>} */
  const found = [];
  steps.forEach((step, at) => {
    const [name, text] = [trim(step.name), trim(step.text)];
    const say = (/** @type {"name" | "text" | "place"} */ part, why) => why && found.push({ at, part, why });
    if (name && !NAME.test(name)) say("name", "Use letters, digits, _ and -: at most 32, and not digits alone.");
    else if (TAKEN.includes(names[at])) say("name", `{${name}} means something else in a prompt. Take another name.`);
    else if (name && names.indexOf(names[at]) < at) say("name", `Step ${names.indexOf(names[at]) + 1} has that name.`);

    // a Script that had no command in an old note is left as it is, and does nothing
    const idle = !text && step.kind === "script" && step.from > 0 && !step.was && old;
    if (!text && !idle) say("text", step.kind === "script" ? "Enter a command or remove this step." : "Enter instructions or remove this step.");
    else if (holdsHeading(text)) say("text", "It cannot hold a step’s heading, such as ## Script. Add a step instead.");
    else if (step.kind === "script" && text.split("\n").some((line) => trim(line).startsWith("```"))) say("text", "Write the command alone, without ``` lines.");
    else say("text", ahead(steps, at));

    say("place", misplaced(steps, at));
    if (step.kind === "handoff" && !steps.some((one) => one !== step && trim(one.text))) say("place", "A Handoff needs a step above it that lists its items.");
    if (idle && !steps.some((one) => one.kind === "prompt")) say("text", "Write a command: the job does nothing without one.");
  });
  if (outOfOrder(steps)) found.push({ at: steps.findIndex(({ kind }) => kind === "script"), part: "name", why: "Give it a name: without one, a Script runs before the Prompt." });
  return found;
}

// ---- changing ----

/** Which kinds can be added now. */
export const addable = (steps) => (steps.length >= STEPS_MAX ? [] : KINDS.filter((kind) => (kind === "handoff" ? steps.length > 0 && !steps.some((step) => step.kind === kind) : kind !== "follow-up" || steps.some((step) => step.kind === "prompt"))));

/** Where a new step goes: at the end, but above the Handoff that ends the list. */
export const placeOf = (steps, kind) => (kind !== "handoff" && steps.at(-1)?.kind === "handoff" ? steps.length - 1 : steps.length);

export const moved = (steps, i, by) => steps.map((step, at) => (at === i ? steps[i + by] : at === i + by ? steps[i] : step));

/** Whether a step can go up (-1) or down (1): not where the core would not have it. */
export function movable(steps, i, by) {
  if (!steps[i] || !steps[i + by]) return false;
  const wrong = (list) => list.filter((_, at) => misplaced(list, at)).length;
  return wrong(moved(steps, i, by)) <= wrong(steps);
}

/** The step that needs a name for the list to run as it is shown, if one does. */
export const nameless = (steps) => (outOfOrder(steps) ? steps.find(({ kind }) => kind === "script") : undefined);

/** What a prompt can say at a step, as `{…}`: each with what it stands for. @returns {[string, string][]} */
export function fills(steps, i) {
  const { kind } = steps[i];
  const above = steps.slice(0, i);
  const old = isOld(steps);
  const script = (old ? steps : above).some((step) => step.kind === "script");
  /** @type {[string, string][]} */
  const item = [["key", "the item’s key"], ["folder", "its folder"], ["title", "its title"], ["item_file", "the file with its text"]];
  if (kind === "script") return [];
  return [
    ...(kind === "handoff" ? item : []),
    ...(!old && kind !== "handoff" ? /** @type {[string, string][]} */ ([["out", "the file to write its output to"]]) : []),
    ...(!old && i > 0 ? /** @type {[string, string][]} */ ([["prev", "the output of the step above"]]) : []),
    ...above.filter(({ name }) => trim(name)).map(({ name }) => /** @type {[string, string]} */ ([trim(name), `the output of ${trim(name)}`])),
    ...(script && kind !== "handoff" ? /** @type {[string, string][]} */ ([["script_output", "the output of the first script"]]) : []),
  ];
}

// ---- writing ----

/**
 * The lines of a note's body with `steps` in them, as `form_write_steps` has them. A step that did not
 * change stays as it is written, one that did is written again in its place, a new one goes next to the one
 * above it. Only another order than the note's writes all of them again, where the first one was. A Script
 * that had no command keeps what it says when it gets one: the core's form drops that.
 * @param {string[]} lines
 * @param {Step[]} steps
 * @param {string} cr what ends each line besides its `\n`
 */
export function writeSteps(lines, steps, cr = "") {
  const { steps: spans, recent } = find(lines);
  const kept = spans.map(() => -1); // each step of the note: which of `all` it is
  /** @type {{ kind: Kind, name: string, text: string, k: number }[]} */
  const all = [];
  for (const step of steps) {
    const at = step.from - 1;
    const k = spans[at]?.kind === step.kind && kept[at] < 0 ? at : -1;
    const text = trim(step.text);
    if (!text && (k < 0 || step.kind !== "script" || spans[k].text)) continue;
    if (k >= 0) kept[k] = all.length;
    all.push({ kind: step.kind, name: trim(step.name), text, k });
  }
  const old = all.filter(({ k }) => k >= 0);
  const rising = (value) => old.every((one, i) => i === 0 || value(one) >= value(old[i - 1]));
  const inPlace = rising(({ k }) => k) || (old.length === all.length && isOld(all) && rising(({ kind }) => KINDS.indexOf(kind)));
  // a note has one word for its scripts: ## Check is the old one
  const check = old.some(({ kind, k }) => kind === "script" && spans[k].check);

  const blank = (line) => !trim(line);
  const written = (text) => text.split("\n").map((line) => bare(line) + cr);
  /** Without the blank lines at its end. */
  const cut = (from, to) => {
    while (to > from && blank(lines[to - 1])) to--;
    return lines.slice(from, to);
  };
  /** A step's own lines, without blank ones after them. */
  const section = ({ kind, name, text, k }) => {
    const span = spans[k];
    const word = kind === "script" && (span ? span.check : check) ? "Check" : TITLES[kind];
    const head = span && span.name === name ? bare(lines[span.head]) + cr : `## ${word}${name ? `: ${name}` : ""}${cr}`;
    if (span && span.text === text) return [head, ...cut(span.head + 1, span.end)];
    if (span && kind === "script") {
      // only the command: what is around its fence stays
      const [open, close] = fences(lines.slice(span.head + 1, span.end)).map((i) => (i < 0 ? i : i + span.head + 1));
      if (close > 0) return [head, ...lines.slice(span.head + 1, open + 1), ...written(text), ...cut(close, span.end)];
    }
    if (kind !== "script") return [head, ...written(text)];
    // what a section without a whole fence has stays under the new one, which has to be its first
    const rest = span ? cut(span.head + 1, span.end) : [];
    return [head, ...written(`\`\`\`sh\n${text}\n\`\`\``), ...(rest.length > 0 && !blank(rest[0]) ? [cr] : []), ...rest];
  };

  // where the new ones go: under the step above them that stays, else over the one below, else where the first was
  const under = spans.map(() => /** @type {typeof all} */ ([]));
  const over = spans.map(() => /** @type {typeof all} */ ([]));
  /** @type {typeof all} */
  const rest = [];
  all.forEach((one, i) => {
    if (!inPlace) return rest.push(one);
    if (one.k >= 0) return;
    const above = all.slice(0, i).findLast(({ k }) => k >= 0);
    const below = all.slice(i).find(({ k }) => k >= 0);
    (above ? under[above.k] : below ? over[below.k] : rest).push(one);
  });
  const restAt = spans[0]?.head ?? (recent < 0 ? lines.length : recent);

  /** @type {string[]} */
  const out = [];
  const block = (one) => {
    if (out.length > 0 && !blank(out[out.length - 1])) out.push(cr);
    out.push(...section(one), cr);
  };
  let gone = false; // the last step went: the blank lines before it go too
  for (let i = 0; i <= lines.length; ) {
    if (i === restAt) rest.forEach(block);
    if (i === lines.length) break;
    const k = spans.findIndex((span) => span.head === i);
    if (k < 0) {
      out.push(lines[i++]);
      continue;
    }
    const span = spans[k];
    over[k].forEach(block);
    const one = inPlace ? all[kept[k]] : undefined;
    if (one) {
      if (one.text === span.text && one.name === span.name) out.push(...lines.slice(span.head, span.end));
      else if (one.text === span.text) out.push(...section(one), ...lines.slice(span.head + 1 + cut(span.head + 1, span.end).length, span.end));
      else out.push(...section(one), ...(span.end < lines.length ? [cr] : []));
    }
    under[k].forEach(block);
    gone = !one && under[k].length === 0 && span.end === lines.length;
    i = span.end;
  }
  if (gone) while (out.length > 0 && blank(out[out.length - 1])) out.pop();
  return out;
}
