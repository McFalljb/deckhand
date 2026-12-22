// A job is a note: flat frontmatter, a title, and its steps. The form changes only the lines whose
// value it changed, so what it does not show (other keys, comments, Recent runs) stays as written.
// The core reads the note again before it writes it: these checks say sooner what it would refuse.

/** The settings under "More settings": the note's key, its label and what an empty field shows. */
export const MORE = [
  ["hours", "Active hours", "07-22"],
  ["max_cost", "Max cost", "USD"],
  ["touches", "Touches", "Paths, separated by commas"],
  ["worktree", "Fresh worktree", "true or false"],
  ["script_timeout", "Script timeout", "5m"],
  ["script_env", "Script environment", "Names, separated by commas"],
  ["max_sessions", "Handoff sessions", "5"],
  ["handoff_model", "Handoff model", "pi default"],
];
const LISTS = new Set(["touches", "script_env"]);
/** Every key the form writes, in the order new ones are added. */
const KEYS = ["enabled", "schedule", "folder", "for_project", "access", "notify", "model", "timeout", "max_turns", ...MORE.map(([key]) => key)];

/** What a new job is until the user says otherwise. */
export const BLANK = {
  name: "", prompt: "", plain: true, enabled: "true", schedule: "manual", folder: "", for_project: "none", access: "read", notify: "always", model: "", timeout: "", max_turns: "",
  ...Object.fromEntries(MORE.map(([key]) => [key, ""])),
};

const STEP = /^## (?:script|check|prompt|follow-up|handoff)(?:\s*:\s*(?!\d+\s*$)[A-Za-z0-9_-]{1,32})?\s*$/i;
const RECENT = /^## recent runs\s*$/i;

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
const items = (text) => text.split(",").map((one) => one.trim()).filter(Boolean);

/** Where things are in a note's lines, `null` without frontmatter. */
function places(lines) {
  const end = lines[0]?.trimEnd() === "---" ? lines.findIndex((line, i) => i > 0 && line.trimEnd() === "---") : -1;
  if (end < 0) return null;
  const section = lines.findIndex((line, i) => i > end && line.startsWith("## "));
  const title = lines.findIndex((line, i) => i > end && (section < 0 || i < section) && line.startsWith("# "));
  const steps = lines.flatMap((line, i) => (i > end && STEP.test(line) ? [i] : []));
  const recent = lines.findIndex((line, i) => i > end && RECENT.test(line));
  return { end, title, steps, recent, last: recent < 0 ? lines.length : recent };
}

/**
 * The form of a note, or why it has none. `plain`: it has one unnamed Prompt and `prompt` is its text;
 * otherwise `prompt` is all of its steps, headings included.
 */
export function readNote(text) {
  const lines = text.split(/\r?\n/);
  const at = places(lines);
  if (!at) return { error: "The note has no frontmatter. Edit it as a note." };
  if (at.recent >= 0 && at.steps.some((step) => step > at.recent)) return { error: "The note has steps after its Recent runs. Edit it as a note." };
  const form = { ...BLANK, enabled: "false", for_project: "", schedule: "" };
  let summary = "";
  let list = ""; // the key whose list goes on over the next lines
  for (const line of lines.slice(1, at.end)) {
    const [, item] = /^\s*-\s+(.*)$/.exec(line) ?? [];
    if (list && item) form[list] = [...items(form[list]), scalar(item)].join(", ");
    const [, key, raw] = /^([\w-]+):(.*)$/.exec(line) ?? [];
    if (key) list = LISTS.has(key) && !scalar(raw) ? key : "";
    if (key === "summary") summary = scalar(raw);
    if (KEYS.includes(key)) form[key] = LISTS.has(key) ? items(raw.trim().replace(/^\[|\]\s*(?:#.*)?$/g, "")).map(scalar).join(", ") : scalar(raw);
  }
  form.name = at.title < 0 ? summary : lines[at.title].slice(2).trim();
  form.plain = at.steps.length === 0 || (at.steps.length === 1 && /^## prompt\s*$/i.test(lines[at.steps[0]]));
  if (at.steps.length > 0) form.prompt = lines.slice(at.steps[0] + (form.plain ? 1 : 0), at.last).join("\n").trim();
  return { form };
}

/** `text` with what differs from its own form written into it. */
export function writeNote(text, form) {
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  const lines = text.split(/\r?\n/);
  const { form: old } = readNote(text);
  let at = places(lines);
  if (form.prompt.trim() !== old.prompt) {
    const [from, to] = at.steps.length > 0 ? [at.steps[0], at.last] : [at.last, at.last];
    const gap = lines[from - 1].trim() ? [""] : [];
    lines.splice(from, to - from, ...gap, ...(form.plain ? ["## Prompt"] : []), ...form.prompt.trim().split(/\r?\n/), "");
  }
  if (form.name.trim() !== old.name) {
    if (at.title < 0) lines.splice(at.end + 1, 0, `# ${form.name.trim()}`, "");
    else lines[at.title] = `# ${form.name.trim()}`;
    // a summary that only repeated the name follows it
    const summary = lines.findIndex((line, i) => i < at.end && line.startsWith("summary:") && scalar(line.slice(8)) === old.name);
    if (summary >= 0) lines[summary] = `summary: ${quote(form.name.trim())}`;
  }
  for (const key of KEYS) {
    const value = form[key].trim();
    if (value === old[key]) continue;
    at = places(lines);
    const line = LISTS.has(key) ? `${key}: [${items(value).map(quote).join(", ")}]` : `${key}: ${quote(value)}`;
    const had = lines.findIndex((one, i) => i > 0 && i < at.end && one.startsWith(`${key}:`));
    // a list over several lines goes with its key
    let rest = had + 1;
    while (had >= 0 && LISTS.has(key) && /^\s*-(\s|$)/.test(lines[rest]) && rest < at.end) rest++;
    if (had >= 0) lines.splice(had, rest - had, ...(value ? [line] : []));
    else if (value) lines.splice(at.end, 0, line);
  }
  return lines.join(eol);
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

/** What keeps the form from being saved, by field. */
export function formErrors(form) {
  const found = {
    name: !form.name.trim() ? "A job needs a name." : "",
    schedule: scheduleError(form.schedule),
    prompt: !form.prompt.trim() ? "Say what the job should do." : "",
    timeout: form.timeout.trim() && !/^0*[1-9]\d*[smhd]$/.test(form.timeout.trim()) ? "Write a time: 20m." : "",
    max_turns: form.max_turns.trim() && !/^0*[1-9]\d*$/.test(form.max_turns.trim()) ? "Write a whole number." : "",
    max_cost: form.max_cost.trim() && !(Number(form.max_cost) > 0) ? "Write an amount: 0.50." : "",
    folder: form.folder.trim() && !/^(~$|~\/|\/)/.test(form.folder.trim()) ? "Write a whole path: ~/work or /srv." : "",
  };
  const lines = form.prompt.split(/\r?\n/);
  if (!found.prompt && form.plain && lines.some((line) => STEP.test(line) || RECENT.test(line))) found.prompt = "It cannot hold a step’s heading, such as ## Script. Add steps in the note.";
  if (!found.prompt && !form.plain && !STEP.test(form.prompt.trim().split(/\r?\n/)[0])) found.prompt = "Start with a step’s heading: ## Prompt or ## Script.";
  return Object.fromEntries(Object.entries(found).filter(([, why]) => why));
}
