// A job is a note: flat frontmatter, a title, and its steps (steps.js). The form changes only the lines
// whose value it changed, so what it does not show (other keys, comments, Recent runs) stays as written.
// The core reads the note again before it writes it: these checks say sooner what it would refuse.

import { readSteps, stepErrors, trim, unlistable, writeSteps } from "./steps.js";

/** @typedef {import("./steps.js").Kind} Kind */
/** @typedef {import("./steps.js").Step} Step */
/** @typedef {ReturnType<typeof stepErrors>} StepErrors */
/**
 * @typedef {{
 *   name: string, steps: Step[],
 *   enabled: string, schedule: string, folder: string, for_project: string,
 *   access: string, notify: string, model: string, timeout: string,
 *   max_turns: string, hours: string, max_cost: string, touches: string,
 *   worktree: string, script_timeout: string, script_env: string,
 *   max_sessions: string, handoff_model: string,
 *   [key: string]: string | Step[]
 * }} FormValues
 */
/** @typedef {{ name?: string, steps?: StepErrors, [key: string]: string | StepErrors | undefined }} FormErrors */

const LISTS = new Set(["touches", "script_env"]);
/** Every key the form writes, in the order new ones are added. */
export const KEYS = ["enabled", "schedule", "folder", "for_project", "access", "notify", "model", "timeout", "max_turns", "hours", "max_cost", "touches", "worktree", "script_timeout", "script_env", "max_sessions", "handoff_model"];

/** @param {Kind} kind @returns {Step} */
export const newStep = (kind, text = "") => ({ kind, name: "", text, from: 0, was: text });

/** What a new job is until the user says otherwise. @type {FormValues} */
export const BLANK = /** @type {FormValues} */ ({ ...Object.fromEntries(KEYS.map((key) => [key, ""])), name: "", steps: [newStep("prompt")], enabled: "true", schedule: "manual", for_project: "none", access: "read", notify: "always" });

/** An id for a new job, as the core makes them. */
export const newId = () => Math.floor(Math.random() * 0x1000000).toString(16).padStart(6, "0");

/** The note of a new job before its form is written into it: matches the core's template (crates/deckhand-core/src/jobs/form.rs). */
export function newNote(id, name) {
  const at = new Date();
  const two = (n) => String(n).padStart(2, "0");
  return `---
type: job
project: atlas
date: ${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}
status: active
tags: [job]
updated_by: deckhand
id: ${quote(id)}
summary: ${quote(name.trim())}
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

const SHA256_K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

/** The core's name for a note's text: SHA-256 over its UTF-8 bytes, 64 lower-case hex digits (`crates/deckhand-core/src/jobs/mod.rs`). */
export function noteHash(text) {
  const bytes = new TextEncoder().encode(text);
  const len = bytes.length;
  const total = ((len + 9 + 63) >> 6) << 6;
  const buf = new Uint8Array(total);
  buf.set(bytes);
  buf[len] = 0x80;
  const view = new DataView(buf.buffer);
  const bits = len * 8;
  view.setUint32(total - 8, Math.floor(bits / 0x100000000), false);
  view.setUint32(total - 4, bits >>> 0, false);

  let [h0, h1, h2, h3, h4, h5, h6, h7] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
  const w = new Uint32Array(64);
  for (let off = 0; off < total; off += 64) {
    for (let i = 0; i < 16; i++) w[i] = view.getUint32(off + i * 4, false);
    for (let i = 16; i < 64; i++) {
      const s0 = ((w[i - 15] >>> 7) | (w[i - 15] << 25)) ^ ((w[i - 15] >>> 18) | (w[i - 15] << 14)) ^ (w[i - 15] >>> 3);
      const s1 = ((w[i - 2] >>> 17) | (w[i - 2] << 15)) ^ ((w[i - 2] >>> 19) | (w[i - 2] << 13)) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
    }
    let [a, b, c, d, e, f, g, h] = [h0, h1, h2, h3, h4, h5, h6, h7];
    for (let i = 0; i < 64; i++) {
      const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
      const ch = (e & f) ^ (~e & g);
      const t1 = (h + S1 + ch + SHA256_K[i] + w[i]) >>> 0;
      const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const t2 = (S0 + maj) >>> 0;
      h = g;
      g = f;
      f = e;
      e = (d + t1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (t1 + t2) >>> 0;
    }
    h0 = (h0 + a) >>> 0;
    h1 = (h1 + b) >>> 0;
    h2 = (h2 + c) >>> 0;
    h3 = (h3 + d) >>> 0;
    h4 = (h4 + e) >>> 0;
    h5 = (h5 + f) >>> 0;
    h6 = (h6 + g) >>> 0;
    h7 = (h7 + h) >>> 0;
  }
  return [h0, h1, h2, h3, h4, h5, h6, h7].map((n) => n.toString(16).padStart(8, "0")).join("");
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

/** The form of a note, or why it has none. @returns {{ form?: FormValues, error?: string }} */
export function readNote(text) {
  const note = parts(text);
  if (!note) return { error: "The note has no frontmatter. Edit it as a note." };
  const error = unlistable(note.body);
  if (error) return { error };
  /** @type {FormValues} */
  const form = { ...BLANK, enabled: "false", for_project: "", schedule: "", steps: readSteps(note.body) };
  let summary = "";
  let list = ""; // the key whose list goes on over the next lines
  for (const line of note.head.slice(1, -1)) {
    const [, item] = /^\s*-\s+(.*?)\r?$/.exec(line) ?? [];
    if (list && item) form[list] = joinItems([...splitItems(String(form[list])), scalar(item)]);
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

/** `text` with what differs from its own form written into it. @param {string} text @param {FormValues} form */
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
    const value = String(form[key]).trim();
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

/** What is wrong with a schedule, "" when nothing is. Matches the core's rules (crates/deckhand-core/src/jobs/note.rs). */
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
  return wrong ? `Check the ${wrong[0]} field. Use values from ${wrong[1]} to ${wrong[2]}.` : "";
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

/** What keeps the form from being saved, by field; of its steps, `stepErrors`. @param {FormValues} form @returns {FormErrors} */
export function formErrors(form) {
  const steps = stepErrors(form.steps);
  const [lister, last] = form.steps.slice(-2);
  /** @type {FormErrors} */
  const found = {
    name: !form.name.trim() ? "A job needs a name." : "",
    schedule: scheduleError(form.schedule),
    ...Object.fromEntries(CHECKS.map(([key, good, why]) => [key, String(form[key]).trim() && !good(String(form[key]).trim()) ? why : ""])),
    steps: steps.length > 0 ? steps : undefined,
  };
  // pi writes down what is handed off
  if (last?.kind === "handoff" && lister?.kind !== "script" && form.access === "read") found.access = "Its Handoff comes after a prompt, which has to write a list of items: choose Full.";
  return Object.fromEntries(Object.entries(found).filter(([, why]) => why));
}
