// The steps of a job's note as the form reads, checks and writes them, over made-up lists. The core has
// the last word: what is expected here is held against it by crates/deckhand-core/src/jobs/tests/corpus.rs,
// which reads tests/job-notes/cases.json. After a change of the rules, write that file again:
//   JOB_NOTES_WRITE=1 bun test window/defaults/tests/jobs_steps.test.ts

import { describe, expect, test } from "bun:test";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import type { Step } from "../panels/jobs/steps.js";
import { load } from "./load";

const [Note, Steps] = (await load({}, "panels/jobs/note.js", "panels/jobs/steps.js")) as [typeof import("../panels/jobs/note.js"), typeof import("../panels/jobs/steps.js")];

const CASES = new URL("../../../tests/job-notes/cases.json", import.meta.url).pathname;
const FRONT = "---\nid: st1\nenabled: true\nschedule: manual\nfolder: ~\naccess: full\nnotify: always\n# a comment the form never shows\nrun_agent: always\nsummary: Steps\n---\n# Steps\n\nIntro line, no step's.\n\n";
const RECENT = "## Recent runs\n<!-- written by Deckhand; edits here are overwritten -->\n- 2026-12-09 ok\n";
const SCRIPT = "## Script\n```sh\ncollect --json\n```\n\n";

const read = (text: string): Record<string, any> => Note.readNote(text).form!;
const kinds = (steps: Step[]) => steps.map(({ kind, name }) => (name ? `${kind}:${name}` : kind)).join();
const step = (kind: Step["kind"], text: string, name = ""): Step => ({ ...Note.newStep(kind, text), name });
/** `text` with its steps changed by `change`. */
const edit = (text: string, change: (steps: Step[]) => Step[]) => {
  const form = read(text);
  return Note.writeNote(text, { ...form, steps: change(form.steps) });
};
const at = (i: number, more: Partial<Step>) => (steps: Step[]) => steps.map((one, k) => (k === i ? { ...one, ...more } : one));
const whys = (steps: Step[]) => Steps.stepErrors(steps).map(({ at, part }) => `${at} ${part}`);

// ---- made-up notes and edits ----

/** The same numbers every time (mulberry32). */
function dice(seed: number) {
  const next = () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const below = (n: number) => Math.floor(next() * n);
  return { below, one: <T>(list: readonly T[]): T => list[below(list.length)], chance: (p: number) => next() < p };
}
type Dice = ReturnType<typeof dice>;

const TEXTS = ["Go.", "Read {prev}.\nWrite {out}.", "Use {found} and {later}.", "Answer with:\n## Notes\n### Script\n- a", "Look { at {a} }.", "Tab\there  \n\nthen  this", "{Found} é ✓"];
const COMMANDS = ["ls", "collect --json\ncount", "echo '{found}'", "  indented\n\tand tabbed"];
const NAMES = ["found", "later", "a", "fix-it", "B_2"];
const WORDS: Record<string, string[]> = { script: ["Script", "script", " Script ", "SCRIPT"], prompt: ["Prompt", " prompt", "PROMPT\t"], "follow-up": ["Follow-up", "FOLLOW-UP"], handoff: ["Handoff", "handoff "] };

function section(d: Dice, kind: string, check: boolean) {
  const word = check && kind === "script" ? d.one(["Check", "check"]) : d.one(WORDS[kind]);
  const head = `## ${word}${d.chance(0.35) ? `:${d.one(["", " ", "  "])}${d.one(NAMES)}` : ""}`;
  const gap = d.one(["", "\n", "\n", "\n\n"]);
  if (kind !== "script") return `${head}\n${d.chance(0.07) ? "" : `${d.one(["", "\n"])}${d.one(TEXTS)}\n`}${gap}`;
  if (d.chance(0.25)) return `${head}\n${d.one(["", "To do.\n", "To do.\n\n## Notes\nMine.\n", "To do.\n```sh\nhalf\n", "```\n"])}${gap}`;
  return `${head}\n${d.one(["", "Some prose.\n"])}\`\`\`${d.one(["sh", "bash", ""])}\n${d.one(COMMANDS)}\n\`\`\`\n${d.one(["", "", "More prose.\n", "## Notes\nMine.\n", "```\nnot run\n```\n"])}${gap}`;
}

function madeNote(d: Dice) {
  const check = d.chance(0.15);
  const parts = Array.from({ length: d.one([0, 1, 1, 2, 2, 2, 3, 3, 4, 5]) }, () => section(d, d.one(["script", "script", "prompt", "prompt", "prompt", "follow-up", "handoff"]), check !== d.chance(0.02)));
  if (d.chance(0.8)) parts.splice(d.chance(0.9) ? parts.length : d.below(parts.length + 1), 0, RECENT + d.one(["", "\n"]));
  const text = FRONT + parts.join("");
  const whole = d.chance(0.1) ? text.trimEnd() : text;
  return d.chance(0.15) ? whole.replaceAll("\n", "\r\n") : whole;
}

/** What a user can do to a list, and what they can type wrong. */
function change(d: Dice, steps: Step[]): Step[] {
  const i = d.below(steps.length || 1);
  switch (d.below(7)) {
    case 0:
    case 1: {
      const kind = d.one(d.chance(0.9) && Steps.addable(steps).length > 0 ? Steps.addable(steps) : Steps.KINDS);
      const place = Steps.placeOf(steps, kind);
      return steps.length > 11 ? steps : [...steps.slice(0, place), step(kind, d.chance(0.05) ? " " : d.one(kind === "script" ? COMMANDS : TEXTS), d.chance(0.4) ? d.one(NAMES) : ""), ...steps.slice(place)];
    }
    case 2:
      return steps.filter((_, k) => k !== i);
    case 3:
    case 4: {
      const by = d.one([-1, 1]);
      return steps[i] && steps[i + by] ? Steps.moved(steps, i, by) : steps;
    }
    case 5:
      return at(i, { name: d.one([...NAMES, "", "", "two words", "42", "Prev", "FOUND"]) })(steps);
    default:
      return at(i, { text: d.one([...(steps[i]?.kind === "script" ? COMMANDS : TEXTS), ...TEXTS.slice(0, 1), "a\n## Script\nb", "```\nls", " "]) })(steps);
  }
}

/** Notes that are there already, each with edits of its steps, and what comes of them. */
function madeCases(count: number, seed: number) {
  const d = dice(seed);
  const made = [];
  const slim = (steps: Step[]) => steps.map(({ kind, name, text, from }) => ({ kind, name, text, from }));
  while (made.length < count) {
    const note = madeNote(d);
    const { form } = Note.readNote(note);
    if (!form) {
      made.push({ note });
      continue;
    }
    let steps: Step[] = form.steps;
    for (let n = d.below(5); n > 0; n--) steps = change(d, steps);
    if (d.chance(0.8)) steps = steps.map((one) => (one.kind === "script" && one.from > 0 && !one.text ? { ...one, text: d.one(COMMANDS) } : one));
    const after = { ...form, steps, access: d.one(["read", "full"]) };
    // the core's own form drops what a Script without a command says, once it gets one
    const filled = steps.some((one) => one.kind === "script" && one.from > 0 && !one.was && one.text.trim());
    made.push({ note, filled, read: slim(form.steps), steps: slim(steps), untouched: Note.sameSteps(steps, form.steps), access: after.access, out: Note.writeNote(note, after), ok: Object.keys(Note.formErrors(after)).length === 0 });
  }
  return made;
}

describe("the steps of a job's note", () => {
  test("what the core is held against is what the form does now", () => {
    const cases = `${madeCases(Number(process.env.JOB_NOTES_COUNT ?? 220), Number(process.env.JOB_NOTES_SEED ?? 7)).map((one) => JSON.stringify(one)).join(",\n")}\n`;
    if (process.env.JOB_NOTES_WRITE) writeFileSync(CASES, `[\n${cases}]\n`);
    expect(existsSync(CASES) && readFileSync(CASES, "utf8") === `[\n${cases}]\n`).toBe(true);
    const made: any[] = JSON.parse(`[${cases}]`);
    // each way is there: a note that cannot be listed, a list that can be saved and one that cannot
    for (const some of [made.filter(({ read }) => !read), made.filter(({ ok }) => ok), made.filter(({ ok }) => ok === false)]) expect(some.length).toBeGreaterThan(9);
    expect(made.filter(({ filled, ok }) => filled && ok).length).toBeGreaterThan(3);
  });

  test("written without a change, a note is itself, whatever is in it", () => {
    const d = dice(1);
    for (let n = 0; n < 1500; n++) {
      const note = madeNote(d);
      const { form } = Note.readNote(note);
      if (form) expect(Note.writeNote(note, form)).toBe(note);
    }
  });

  test("what is written is what is read, and only the steps change", () => {
    const d = dice(2);
    let saved = 0;
    for (let n = 0; n < 3000; n++) {
      const note = madeNote(d);
      const { form } = Note.readNote(note);
      const { steps: there, recent } = Steps.find(note.split("\n"));
      // an old note can have its runs over a step, and cannot be listed once it grows: the core has it so too
      if (!form || (recent >= 0 && there.some(({ head }) => head > recent))) continue;
      let steps: Step[] = form.steps;
      for (let k = 1 + d.below(5); k > 0; k--) steps = change(d, steps);
      if (Steps.stepErrors(steps).length > 0) continue;
      saved++;
      const out = Note.writeNote(note, { ...form, steps });
      const again = read(out).steps;
      const said = (list: Step[]) => list.map(({ kind, name, text }) => [kind, name.trim(), Steps.trim(text)]);
      expect([note, said(again)]).toEqual([note, said(steps)]);
      expect(Note.writeNote(out, read(out))).toBe(out);
      // what is no step's: the frontmatter, what is before the first one, and the runs
      const plain = (text: string) => text.replaceAll("\r\n", "\n");
      expect(plain(out).startsWith(FRONT.trimEnd())).toBe(true);
      expect(plain(out).includes(RECENT.trimEnd())).toBe(plain(note).includes(RECENT.trimEnd()));
      expect(/[^\r]\n/.test(out)).toBe(/[^\r]\n/.test(note));
      // a step that was let be is as it was written, its heading too, but for the blank lines after it
      const own = (text: string, one: { head: number; end: number }) => text.split("\n").slice(one.head, one.end).join("\n").trimEnd();
      // and a script keeps what is around its command, whatever becomes of that
      const around = (text: string, one: { head: number; end: number }) => {
        const lines = text.split(/\r?\n/).slice(one.head + 1, one.end);
        const [open, close] = lines.flatMap((line, k) => (line.startsWith("```") ? [k] : []));
        return lines.filter((line, k) => line.trim() && (close === undefined || k < open || k > close));
      };
      const [was, is] = [Steps.find(note.split("\n")).steps, Steps.find(out.split("\n")).steps];
      steps.forEach((one, i) => {
        const before = was[one.from - 1];
        const after = is[again[i].from - 1];
        if (before && before.name === one.name.trim() && before.text === Steps.trim(one.text)) expect(own(out, after)).toBe(own(note, before));
        if (before && one.kind === "script") expect([note, out, around(out, after)]).toEqual([note, out, around(note, before)]);
      });
    }
    expect(saved).toBeGreaterThan(500);
  });

  // ---- Rust core form step contract (crates/deckhand-core/src/jobs/form.rs) ----

  test("an old note stays as it is written, unless its list grows or a step is named", () => {
    const below = `${FRONT}## Prompt\nFix {script_output}.\n\n${SCRIPT}${RECENT}`;
    expect(kinds(read(below).steps)).toBe("script,prompt"); // the order it runs in
    expect(edit(below, at(1, { text: "Fix all of {script_output}." }))).toBe(below.replace("Fix {", "Fix all of {"));
    const other = Steps.moved(read(below).steps, 0, 1);
    expect(whys(other)).toEqual(["1 name"]);
    expect(Steps.nameless(other)).toBe(other[1]);
    expect(edit(below, () => other)).toBe(below); // it would run as before
    expect(edit(below, (steps) => [...steps, step("handoff", "Fix {key}.")])).toBe(`${FRONT}${SCRIPT}## Prompt\nFix {script_output}.\n\n## Handoff\nFix {key}.\n\n${RECENT}`);
    expect(edit(below, at(1, { name: "fix" }))).toBe(`${FRONT}${SCRIPT}## Prompt: fix\nFix {script_output}.\n\n${RECENT}`);
  });

  test("a step is named, added, removed and written in its place; another order writes them all again", () => {
    const note = `${FRONT}## Check\n\`\`\`sh\ncollect\n\`\`\`\n\n## Prompt: triage\nGroup {prev} by repo.\nWrite it to {out}.\n\n## Follow-up\nDouble-check the riskiest two.\n\n${RECENT}`;
    expect(kinds(read(note).steps)).toBe("script,prompt:triage,follow-up");
    expect(edit(note, at(0, { name: "findings" }))).toBe(note.replace("## Check\n", "## Check: findings\n"));
    expect(edit(note, (steps) => [...steps.slice(0, 2), step("script", "summarize {prev}"), steps[2]])).toBe(note.replace("## Follow-up\n", "## Check\n```sh\nsummarize {prev}\n```\n\n## Follow-up\n"));
    expect(edit(note, (steps) => steps.slice(0, 2))).toBe(note.replace("## Follow-up\nDouble-check the riskiest two.\n\n", ""));
    const up = (steps: Step[]) => at(0, { text: "Group them.\nWrite it to {out}." })(Steps.moved(steps, 1, -1));
    expect(edit(note, up)).toBe(`${FRONT}## Prompt: triage\nGroup them.\nWrite it to {out}.\n\n## Check\n\`\`\`sh\ncollect\n\`\`\`\n\n## Follow-up\nDouble-check the riskiest two.\n\n${RECENT}`);
  });

  test("a command is written between its own fence lines, and one that was cleared is refused", () => {
    const note = `${FRONT}## Script: found\nWhat it collects.\n\`\`\`bash\ncollect --json\n\`\`\`\nThen, by hand:\n\`\`\`sh\nnot-run\n\`\`\`\n## Notes\nMine.\n\n## Prompt\nFix {found}.\n\n## Follow-up\nAnd the rest.\n\n${RECENT}`;
    for (const text of [note, note.replaceAll("\n", "\r\n")]) expect(edit(text, at(0, { text: "collect --all\ncount" }))).toBe(text.replace("collect --json", text === note ? "collect --all\ncount" : "collect --all\r\ncount"));
    expect(whys(at(0, { text: "  " })(read(note).steps))).toEqual(["0 text"]);
    const idle = `${FRONT}## Script\nTo do.\n\n## Prompt\nLook.\n\n${RECENT}`;
    expect([whys(read(idle).steps), edit(idle, at(1, { text: "Look there." }))]).toEqual([[], idle.replace("Look.", "Look there.")]);
    // one that gets its first command keeps what it says, also a fence that was never closed
    for (const says of ["To do.\n\n## Notes\nMine.\n", "To do.\n```sh\nhalf\n"]) expect(edit(idle.replace("To do.\n", says), at(0, { text: "ls" }))).toBe(idle.replace("To do.\n", `\`\`\`sh\nls\n\`\`\`\n\n${says}`));
  });

  test("a new job has its steps where the template's empty Prompt was", () => {
    const steps = [step("script", "collect", "found"), step("prompt", "Read {found}; write to {out}.")];
    expect(Note.writeNote(Note.newNote("a1b2c3", "New"), { ...Note.BLANK, name: "New", folder: "~", steps })).toContain("# New\n\n## Script: found\n```sh\ncollect\n```\n\n## Prompt\nRead {found}; write to {out}.\n\n## Recent runs\n");
  });

  test("what the list may be", () => {
    const wrong: [Step[], string[]][] = [
      [[], ["-1 place"]],
      [[step("prompt", "a")], []],
      [[step("prompt", "  ")], ["0 text"]],
      [[step("script", "")], ["0 text"]],
      ...["two words", "42", "Prev", "item_file", "x".repeat(33)].map((name): [Step[], string[]] => [[step("prompt", "a", name)], ["0 name"]]),
      [[step("prompt", "a", "x"), step("prompt", "b", "X")], ["1 name"]],
      [[step("prompt", "a\n## Script\nb")], ["0 text"]],
      [[step("script", "```\nls")], ["0 text"]],
      [[step("follow-up", "a"), step("prompt", "b")], ["0 place"]],
      [[step("handoff", "h")], ["0 place"]],
      [[step("script", "ls"), step("handoff", "h"), step("prompt", "b"), step("prompt", "c")], ["1 place"]],
      [[step("script", "ls"), step("handoff", "h"), step("handoff", "i")], ["1 place", "2 place"]],
      [[step("prompt", "read {later}"), step("script", "ls", "later"), step("follow-up", "c")], ["0 text"]],
      [[step("prompt", "a"), step("script", "ls")], ["1 name"]],
      [[step("prompt", "a"), step("script", "ls", "after")], []],
    ];
    for (const [steps, found] of wrong) expect([kinds(steps), whys(steps)]).toEqual([kinds(steps), found]);
  });

  test("what can be added, where it goes, and what can be moved there", () => {
    const [prompt, script, more, handoff] = [step("prompt", "a"), step("script", "b"), step("follow-up", "c"), step("handoff", "d")];
    expect([[], [prompt], [script], [script, handoff], Array(12).fill(prompt)].map((steps) => Steps.addable(steps).join())).toEqual(["script,prompt", "script,prompt,follow-up,handoff", "script,prompt,handoff", "script,prompt", ""]);
    expect([Steps.placeOf([script, handoff], "prompt"), Steps.placeOf([script], "handoff")]).toEqual([1, 1]);
    const list = [prompt, more, script, handoff];
    expect(list.map((_, i) => [Steps.movable(list, i, -1), Steps.movable(list, i, 1)])).toEqual([[false, false], [false, true], [true, false], [false, false]]);
  });

  test("a prompt is told what it can say, as it is filled in", () => {
    const words = (steps: Step[], i: number) => Steps.fills(steps, i).map(([word]) => word).join();
    const old = [step("script", "a"), step("prompt", "b"), step("handoff", "c")];
    expect(old.map((_, i) => words(old, i))).toEqual(["", "script_output", "key,folder,title,item_file"]);
    const named = at(0, { name: "findings" })(old);
    expect([words(named, 1), words(named, 2)]).toEqual(["out,prev,findings,script_output", "key,folder,title,item_file,prev,findings"]);
  });

  test("a note whose steps cannot be listed says so", () => {
    for (const steps of ["## Handoff\na\n\n## Handoff\nb\n", `${SCRIPT}## Check\n\`\`\`\nls\n\`\`\`\n`, `## Prompt: a\nx\n\n${RECENT}\n## Prompt: b\ny\n`, "## Prompt\na\n\n".repeat(13)]) expect(Note.readNote(FRONT + steps).error).toBeString();
  });
});
