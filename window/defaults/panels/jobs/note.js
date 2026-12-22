// A job is a note: flat frontmatter, a title, and its steps (steps.js). The form changes only the lines
// whose value it changed, so what it does not show (other keys, comments, Recent runs) stays as written.
// The core reads the note again before it writes it: these checks say sooner what it would refuse.

import { readSteps, stepErrors, trim, unlistable, writeSteps } from "./steps.js";

/** @typedef {import("./steps.js").Kind} Kind */
/** @typedef {import("./steps.js").Step} Step */

const LISTS = new Set(["touches", "script_env"]);
/** Every key the form writes, in the order new ones are added. */
export const KEYS = ["enabled", "schedule", "folder", "for_project", "access", "notify", "model", "timeout", "max_turns", "hours", "max_cost", "touches", "worktree", "script_timeout", "script_env", "max_sessions", "handoff_model"];

/** @param {Kind} kind @returns {Step} */
export const newStep = (kind, text = "") => ({ kind, name: "", text, from: 0, was: "" });

/** What a new job is until the user says otherwise. @type {Record<string, any>} */
export const BLANK = { ...Object.fromEntries(KEYS.map((key) => [key, ""])), name: "", steps: [newStep("prompt")], enabled: "true", schedule: "manual", for_project: "none", access: "read", notify: "always" };

/** An id for a new job, as the core makes them. */
export const newId = () => Math.floor(Math.random() * 0x1000000).toString(16).padStart(6, "0");

/** The note of a new job before its form is written into it: the core's own template (jobs_note.odin). */
export function newNote(id, name) {
  const at = new Date();
  const two = (n) => String(n).padStart(2, "0");
  return `---
type: job
project: atlas
date: ${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}
status: active
summary: ${quote(name.trim())}
tags: [job]
updated_by: deckhand
id: ${quote(id)}
enabled: true
schedule: manual
folder: ~
access: read
notify: always
---
# ${name.trim()}

## Prompt

## Recent runs
<!-- written by Deckhand; edits here are overwritten -->
`;
}

/** The core's name for a note's text: FNV-1a, 64 bits, over its bytes. */
export function noteHash(text) {
  let hash = 0xcbf29ce484222325n;
  for (const byte of new TextEncoder().encode(text)) hash = ((hash ^ BigInt(byte)) * 0x100000001b3n) & 0xffffffffffffffffn;
  return hash.toString(16).padStart(16, "0");
}

/** A frontmatter value as it is meant: without its quotes or its comment. */
function scalar(raw) {
  const text = raw.trim();
  const quoted = /^"((?:[^"\\]|\\.)*)"\s*(?:#.*)?$/.exec(text);
  if (quoted) return quoted[1].replace(/\\(.)/g, (_, c) => ({ n: "\n", r: "\r", t: "\t" })[c] ?? c);
  const single = /^'((?:[^']|'')*)'\s*(?:#.*)?$/.exec(text);
  return single ? single[1].replaceAll("''", "'") : text.replace(/(^|\s)#.*$/, "").trim();
}

const quote = (text) => (/^[^\s\-?#:"'[\]{}|>&*!%@`,\\]([^#:"'[\]{}|>&*!%@`,\\]*[^\s#:"'[\]{}|>&*!%@`,\\])?$/.test(text) ? text : `"${text.replace(/[\\"]/g, "\\$&")}"`);

/** The things in a list as the form has it: separated by commas, one with a comma of its own in quotes. */
export function splitItems(text) {
  const found = [...text.matchAll(/\s*(?:"((?:[^"]|"")*)"[^,]*|([^,]*))(?:,|$)/g)].map(([, quoted, plain = ""]) => quoted?.replaceAll('""', '"') ?? plain.trim());
  return found.filter(Boolean);
}
const joinItems = (items) => items.map((one) => (/[,"]/.test(one) || one !== one.trim() ? `"${one.replaceAll('"', '""')}"` : one)).join(", ");
/** A list as a note has it on one line: `[a, "b, c"]`. */
function listed(raw) {
  const text = raw.trim();
  if (!text.startsWith("[")) return [scalar(text)].filter(Boolean);
  const found = [];
  for (const [, item, end] of text.slice(1).matchAll(/\s*("(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|[^,\]]*)\s*([,\]]|$)/g)) {
    found.push(scalar(item));
    if (end !== ",") break;
  }
  return found.filter(Boolean);
}

/** The lines of a note's frontmatter and of its body, each with its `\r` when it has one; nothing without frontmatter. */
function parts(text) {
  const lines = text.split("\n");
  const end = lines[0].trimEnd() === "---" ? lines.findIndex((line, i) => i > 0 && line.trimEnd() === "---") : -1;
  return end < 0 ? null : { head: lines.slice(0, end + 1), body: lines.slice(end + 1) };
}

/** Where a note's title is in its body. */
function titleAt(body) {
  const at = body.findIndex((line) => /^##? /.test(line));
  return at >= 0 && body[at].startsWith("# ") ? at : -1;
}

/** The steps of a note that was just written: which is which in it, whether or not a form could be made of it. */
export const stepsOf = (text) => readSteps(parts(text)?.body ?? []);

/** The form of a note, or why it has none. @returns {{ form?: Record<string, any>, error?: string }} */
export function readNote(text) {
  const note = parts(text);
  if (!note) return { error: "The note has no frontmatter. Edit it as a note." };
  const error = unlistable(note.body);
  if (error) return { error };
  /** @type {Record<string, any>} */
  const form = { ...BLANK, enabled: "false", for_project: "", schedule: "", steps: readSteps(note.body) };
  let summary = "";
  let list = ""; // the key whose list goes on over the next lines
  for (const line of note.head.slice(1, -1)) {
    const [, item] = /^\s*-\s+(.*?)\r?$/.exec(line) ?? [];
    if (list && item) form[list] = joinItems([...splitItems(form[list]), scalar(item)]);
    const [, key, raw] = /^([\w-]+):(.*?)\r?$/.exec(line) ?? [];
    if (key) list = LISTS.has(key) && !scalar(raw) ? key : "";
    if (key === "summary") summary = scalar(raw);
    if (KEYS.includes(key)) form[key] = LISTS.has(key) ? joinItems(listed(raw)) : scalar(raw);
  }
  const title = titleAt(note.body);
  form.name = title < 0 ? summary : note.body[title].slice(2).trim();
  return { form };
}

/** Whether two lists of steps say the same, of the same steps of a note. */
export const sameSteps = (a, b) => a.length === b.length && a.every((step, i) => step.kind === b[i].kind && step.from === b[i].from && trim(step.name) === trim(b[i].name) && trim(step.text) === trim(b[i].text));

/** `text` with what differs from its own form written into it. */
export function writeNote(text, form) {
  const { form: old = BLANK } = readNote(text);
  let { head, body } = parts(text) ?? { head: [], body: [] };
  const cr = head[0].endsWith("\r") ? "\r" : "";
  if (!sameSteps(form.steps, old.steps)) {
    // its last line gets an end as the others have, for what may come after it
    const last = body.pop();
    body = writeSteps([...body, ...(last ? [last.replace(/\r?$/, cr)] : []), cr], form.steps, cr);
    if (trim(body[body.length - 1] ?? "")) body.push("");
    else body[Math.max(0, body.length - 1)] = "";
  }
  const name = form.name.trim();
  if (name !== old.name) {
    const title = titleAt(body);
    if (title < 0) body.unshift(`# ${name}${cr}`, cr);
    else body[title] = `# ${name}${cr}`;
    // a summary that only repeated the name follows it
    const summary = head.findIndex((line) => line.startsWith("summary:") && scalar(line.slice(8)) === old.name);
    if (summary >= 0) head[summary] = `summary: ${quote(name)}${cr}`;
  }
  for (const key of KEYS) {
    const value = form[key].trim();
    const items = LISTS.has(key) ? splitItems(value) : [];
    if (value === old[key] || (LISTS.has(key) && joinItems(items) === old[key])) continue;
    const line = `${key}: ${LISTS.has(key) ? `[${items.map(quote).join(", ")}]` : quote(value)}${cr}`;
    const had = head.findIndex((one, i) => i > 0 && one.startsWith(`${key}:`));
    // a list over several lines goes with its key
    let rest = had + 1;
    while (had >= 0 && LISTS.has(key) && /^\s*-(\s|$)/.test(head[rest]) && rest < head.length - 1) rest++;
    if (had >= 0) head.splice(had, rest - had, ...(value ? [line] : []));
    else if (value) head.splice(head.length - 1, 0, line);
  }
  return [...head, ...body].join("\n");
}

/** @type {[string, number, number][]} */
const FIELDS = [["minute", 0, 59], ["hour", 0, 23], ["day of month", 1, 31], ["month", 1, 12], ["weekday", 0, 7]];

/** What is wrong with a schedule, "" when nothing is. The core's own rules (jobs_cron.odin). */
export function scheduleError(schedule) {
  const text = schedule.trim();
  if (!text) return "Say when it runs, or “manual”.";
  if (text === "manual") return "";
  if (text.startsWith("every ")) {
    const [, count, unit] = /^(\d+)([smhd])$/.exec(text.slice(6).trim()) ?? [];
    return Number(count) * { s: 1, m: 60, h: 3600, d: 86400 }[unit] >= 60 ? "" : "Write “every” with m, h or d, at least 1m: every 30m.";
  }
  if (text.startsWith("at ")) {
    const [, year, month, day, hour, minute] = (/^(\d{4})-(\d\d)-(\d\d) (\d\d):(\d\d)$/.exec(text.slice(3).trim()) ?? []).map(Number);
    const days = new Date(Date.UTC(year, month, 0)).getUTCDate();
    return month >= 1 && month <= 12 && day >= 1 && day <= days && hour < 24 && minute < 60 ? "" : "Write a date and a local time: at 2027-01-31 09:00.";
  }
  const parts = text.split(/\s+/);
  if (parts.length !== 5) return "A cron schedule has 5 fields: minute hour day month weekday.";
  const wrong = FIELDS.find(([, low, high], i) =>
    parts[i].split(",").some((part) => {
      const [, from, to, step] = /^(?:\*|(\d+)(?:-(\d+))?)(?:\/(\d+))?$/.exec(part) ?? [undefined, "-1"];
      const first = Number(from ?? low);
      return first < low || Number(to ?? first) > high || first > Number(to ?? high) || step === "0";
    }),
  );
  return wrong ? `Its ${wrong[0]} is not right.` : "";
}

const MODEL = /^[^\s/]+\/\S+$/;
const TIME = /^0*[1-9]\d*[smhd]$/;
/** What is wrong with a field that has words in it, and may have none. @type {[string, (text: string) => boolean, string][]} */
const CHECKS = [
  ["timeout", (text) => TIME.test(text), "Write a time: 20m."],
  ["script_timeout", (text) => TIME.test(text), "Write a time: 5m."],
  ["max_turns", (text) => /^0*[1-9]\d*$/.test(text), "Write a whole number."],
  ["max_sessions", (text) => /^\d+$/.test(text) && Number(text) >= 1 && Number(text) <= 20, "Write a number from 1 to 20."],
  ["max_cost", (text) => Number(text.replace(/^\$/, "")) > 0, "Write an amount: 0.50."],
  ["folder", (text) => /^(~$|~\/|\/)/.test(text), "Write a whole path: ~/work or /srv."],
  ["model", (text) => MODEL.test(text), "Write provider/model."],
  ["handoff_model", (text) => MODEL.test(text) && !text.startsWith("-"), "Write provider/model."],
  ["hours", (text) => /^\d+-\d+$/.test(text) && text.split("-").every((hour) => Number(hour) < 24), "Write two hours: 07-22."],
  ["script_env", (text) => splitItems(text).every((one) => /^[A-Za-z_]\w*$/.test(one) && !/^(DECKHAND|PI_DESK)_/.test(one)), "Write names only, without values: GH_TOKEN. Those of Deckhand itself are not passed on."],
  ["worktree", (text) => text === "false", "Deckhand cannot do that yet. Clear it."],
  ["access", (text) => ["read", "full"].includes(text), "Choose Read only or Full."],
  ["notify", (text) => ["always", "attention", "never"].includes(text), "Choose when it tells you."],
];

/** What keeps the form from being saved, by field; of its steps, `stepErrors`. @returns {Record<string, any>} */
export function formErrors(form) {
  const steps = stepErrors(form.steps);
  const [lister, last] = form.steps.slice(-2);
  /** @type {Record<string, any>} */
  const found = {
    name: !form.name.trim() ? "A job needs a name." : "",
    schedule: scheduleError(form.schedule),
    ...Object.fromEntries(CHECKS.map(([key, good, why]) => [key, form[key].trim() && !good(form[key].trim()) ? why : ""])),
    steps: steps.length > 0 ? steps : "",
  };
  // pi writes down what is handed off
  if (last?.kind === "handoff" && lister.kind !== "script" && form.access === "read") found.access = "Its Handoff comes after a prompt, which has to write a list of items: choose Full.";
  return Object.fromEntries(Object.entries(found).filter(([, why]) => why));
}
