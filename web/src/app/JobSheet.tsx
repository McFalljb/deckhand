// The job sheet (src/ui_job_sheet.odin): New job and Edit job as a form that writes the job's
// note. The core reads the note into the form, writes the form into the note and checks it
// (job_draft: src/core/web_jobs.odin, the window's own procs), so the preview, the next run and
// every message are the window's. Create and Save are job_save, as the window's sheet sends them.
//
//   main:  Name; Project (dropdown); Schedule; Model (dropdown + custom) & Thinking chips;
//          Steps (the job's steps in the order they run, each a card: its number and kind, an
//          optional name, Up, Down, Remove, its text and what it can say (the core's hint); then
//          + Script, + Prompt, + Follow-up, + Handoff); Access; Notify; Advanced (folded:
//          enabled, folder, touches, worktree, the scripts' timeout and env names, the handoff's
//          max sessions and model, hours, limits).
// A core that sends no steps (an older one): a Prompt textarea, and the script's command and the
// handoff's prompt in Advanced, as before steps.
//   right: optional live Markdown preview toggled by "Preview note" (hidden by default).
//
// A job being edited also has Run history (job_runs): each run's status, when, how long, its
// cost and turns, what it said and what it needs you for, newest first.
//
// "Edit as note" turns the sheet into the note's text, editable; "Back to form" reads it into the
// form again (it stays a note while the text does not read). Esc or Cancel closes it and changes
// nothing; with changes it asks first ("Discard your changes?").

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp, type App } from "./ctx.ts";
import { Icon } from "./icons.tsx";
import { jobRuns, runDuration, runWhen, statusIcon, STEP_KINDS, stepAdd, stepMove, stepRemove, STEPS_MAX, type JobRun, type JobStep } from "./jobs.ts";
import { costText, tokensText } from "./usage.ts";

interface Form {
  name: string;
  for_project: string;
  folder: string;
  preset: string;
  every_n: string;
  at: string;
  custom: string;
  prompt: string;
  access: string;
  notify: string;
  model: string;
  hours: string;
  max_cost: string;
  timeout: string;
  max_turns: string;
  // the Advanced settings the window's form leaves as the note has them (a core that sends none:
  // they stay the note's, and the section does not show them)
  enabled?: string; // true | false
  touches?: string; // paths, comma-separated
  worktree?: string; // "" (no line) | false | true
  check?: string; // the ## Script section's command (a note's ## Check, its old name, too)
  script_timeout?: string; // "" = not set (5m)
  script_env?: string; // variable names, comma-separated (their values never leave Deckhand's environment)
  handoff?: string; // the ## Handoff section's prompt
  max_sessions?: string; // "" = not set (5)
  handoff_model?: string; // "" = pi's default
  steps?: JobStep[]; // the steps, in the order they run (a core that sends none: prompt, check and handoff are)
}
interface Owner {
  label: string;
  value: string;
  folder: string;
}
interface ModelEntry {
  id: string;
  thinking: boolean;
}
interface Opened {
  path: string;
  shown: string; // the path as the window shows it (~/…)
  text: string;
  based_on: string;
  id: string;
  date: string;
}

const PRESETS: [string, string][] = [
  ["manual", "Manual"],
  ["hourly", "Hourly"],
  ["every_hours", "Every N hours"],
  ["daily", "Daily"],
  ["weekdays", "Weekdays"],
  ["custom", "Custom"],
];
const ACCESS: [string, string][] = [
  ["read", "Read (look only)"],
  ["full", "Full (pi's tools)"],
];
const NOTIFY = ["always", "attention", "never"];
const THINKING_LEVELS = new Set(["off", "minimal", "low", "medium", "high", "xhigh"]);
const THINKING_CHIPS: [string, string][] = [
  ["", "Default"],
  ["off", "Off"],
  ["minimal", "Minimal"],
  ["low", "Low"],
  ["medium", "Medium"],
  ["high", "High"],
  ["xhigh", "XHigh"],
];
const CUSTOM_MODEL = "__custom__";

const ENABLED: [string, string][] = [
  ["true", "On"],
  ["false", "Off"],
];
const WORKTREE: [string, string][] = [
  ["", "Not set"],
  ["false", "Off"],
  ["true", "On"],
];

const HINTS: Record<string, string> = {
  folder: "~/code/app (where it runs; default: its project's folder)",
  touches: "src/, docs/ (paths it changes, comma-separated)",
  check: "a command, such as: git status --porcelain | grep .",
  script_timeout: "5m",
  script_env: "GH_TOKEN, WIZ_CLIENT_ID (names only)",
  handoff: "Optional: the prompt each opened session gets, one per item",
  "step:script": "A shell command Deckhand runs in the job's folder (## Script)",
  "step:prompt": "What should pi do, and what should its summary say? (## Prompt: a fresh pi)",
  "step:follow-up": "What to ask next, in the same conversation as the Prompt above (## Follow-up)",
  "step:handoff": "The prompt each opened session gets, one per item (## Handoff)",
  max_sessions: "5 (1 to 20 per run)",
  name: "Morning PR triage",
  every_n: "2",
  at: "07:00",
  custom: `cron "0 7 * * 1-5", "every 30m" or "at 2026-11-03 09:00"`,
  prompt: "What should pi do, and what should its summary say?",
  model: "provider/id (default: pi's default)",
  hours: `"07-22": only start in these hours`,
  max_cost: "0.50 (USD per run)",
  timeout: "20m",
  max_turns: "40",
};
const ADVANCED: ["hours" | "max_cost" | "timeout" | "max_turns", string][] = [
  ["hours", "Hours"],
  ["max_cost", "Max cost"],
  ["timeout", "Timeout"],
  ["max_turns", "Max turns"],
];
const STALE = "the note changed on disk since you opened it";

// Whether a form has any Advanced setting (the section opens for it).
export function advancedSet(f: Partial<Form>): boolean {
  const stepped = Array.isArray(f.steps); // the script and the handoff are steps, not Advanced
  return !!(f.hours || f.max_cost || f.timeout || f.max_turns || f.touches || f.worktree || (!stepped && f.check) || f.enabled === "false" || f.script_timeout || f.script_env || (!stepped && f.handoff) || f.max_sessions || f.handoff_model);
}

// job_draft write's fields for a form: its steps as the list's JSON (then prompt, check and
// handoff are not the core's to write), else the fields as before steps.
export function draftFields(f: Form): Record<string, unknown> {
  if (!Array.isArray(f.steps)) return { ...f };
  const { check: _c, handoff: _h, ...rest } = f;
  return { ...rest, prompt: "", steps: JSON.stringify(f.steps) };
}

export function splitJobModel(full: string): { base: string; thinking: string } {
  const s = full.trim();
  if (!s) return { base: "", thinking: "" };
  const slash = s.indexOf("/");
  if (slash < 0) return { base: s, thinking: "" };
  const after = s.slice(slash + 1);
  const colon = after.lastIndexOf(":");
  if (colon < 0) return { base: s, thinking: "" };
  const suffix = after.slice(colon + 1).toLowerCase();
  if (!THINKING_LEVELS.has(suffix)) return { base: s, thinking: "" };
  return { base: s.slice(0, slash + 1 + colon), thinking: suffix };
}

export function joinJobModel(base: string, thinking: string): string {
  const b = base.trim();
  if (!b) return "";
  const t = thinking.trim();
  return t ? `${b}:${t}` : b;
}

// New job / Edit…: the core reads it first, and the sheet opens only with it; a refusal (no main
// folder, no such job) is the window's own message, with no sheet shown and gone.
export async function openJobSheet(app: App, job: string, for_project = "", tab: "form" | "history" = "form") {
  const r = await app.link.run({ type: "job_draft", op: "open", job, for_project });
  if (!r.ok) {
    app.toast(r.error || "Could not open the job", true);
    return;
  }
  app.setOverlay({ job: { job, for_project, data: r.data, tab } });
}

export function JobSheet() {
  const app = useApp();
  const want = app.overlay.job!;
  const [opened, setOpened] = useState<Opened | null>(null);
  const [form, setForm] = useState<Form | null>(null);
  const [owners, setOwners] = useState<Owner[]>([]);
  const [models, setModels] = useState<ModelEntry[]>([]);
  const [defaultModel, setDefaultModel] = useState("");
  const [customModel, setCustomModel] = useState(false);
  const [customHandoffModel, setCustomHandoffModel] = useState(false);
  const [noteMode, setNoteMode] = useState(false);
  const [noteText, setNoteText] = useState("");
  const [showNote, setShowNote] = useState(false);
  const [advanced, setAdvanced] = useState(false);
  const [tab, setTab] = useState<"form" | "history">(want.job && want.tab === "history" ? "history" : "form");
  const [preview, setPreview] = useState<{ text: string; err: string; next: string; next_ok: boolean; warnings?: string[]; hints?: string[] }>({ text: "", err: "", next: "", next_ok: true });
  const [noteErr, setNoteErr] = useState("");
  const [err, setErr] = useState("");
  const [discard, setDiscard] = useState(false);
  const [stale, setStale] = useState(false);
  const [reloadArmed, setReloadArmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const start = useRef<string | null>(null); // the note as the sheet showed it when opened
  const seq = useRef(0);
  const nameField = useRef<HTMLInputElement>(null);
  const customModelField = useRef<HTMLInputElement>(null);
  const close = () => app.setOverlay({ job: null });

  // open: the job's note read into the form, or a new one
  async function load(first = false) {
    let d = first ? want.data : null;
    if (!d) {
      const r = await app.link.run({ type: "job_draft", op: "open", job: want.job, for_project: want.for_project });
      if (!r.ok) {
        app.toast(r.error || "Could not open the job", true);
        close();
        return;
      }
      d = r.data;
    }
    setOpened({ path: d.path, shown: d.shown, text: d.text, based_on: d.based_on, id: d.id, date: d.date });
    setForm(d.form);
    setOwners(d.owners ?? []);
    setModels(Array.isArray(d.models) ? d.models : []);
    setDefaultModel(typeof d.default_model === "string" ? d.default_model : "");
    setCustomModel(false);
    setCustomHandoffModel(false);
    setShowNote(false);
    setAdvanced(advancedSet(d.form));
    setNoteMode(!!d.note);
    setNoteText(d.note ? d.text : "");
    setErr(d.err || "");
    setStale(false);
    setReloadArmed(false);
    setDiscard(false);
    start.current = null;
  }
  useEffect(() => {
    load(true);
  }, [want.job, want.for_project]);

  // the form → the note (preview, what Save would refuse, the next run), after each change
  useEffect(() => {
    if (!opened || !form || noteMode) return;
    const n = ++seq.current;
    const t = window.setTimeout(async () => {
      const r = await app.link.run({ type: "job_draft", op: "write", ...draftFields(form), base: opened.text, id: opened.id, date: opened.date, path: opened.path });
      if (n !== seq.current || !r.ok) return;
      setPreview(r.data);
      if (start.current === null) start.current = r.data.text;
    }, 80);
    return () => window.clearTimeout(t);
  }, [opened, form, noteMode]);

  // note mode: what the parser says about the text
  useEffect(() => {
    if (!opened || !noteMode) return;
    const n = ++seq.current;
    const t = window.setTimeout(async () => {
      const r = await app.link.run({ type: "job_draft", op: "read", text: noteText, path: opened.path });
      if (n !== seq.current || !r.ok) return;
      setNoteErr(r.data.err || "");
      if (start.current === null) start.current = noteText;
    }, 120);
    return () => window.clearTimeout(t);
  }, [opened, noteMode, noteText]);

  useEffect(() => {
    if (form && !noteMode && !app.phone) nameField.current?.focus();
  }, [!!form]);

  const nowText = noteMode ? noteText : preview.text;
  const changed = start.current !== null && nowText !== start.current;

  function cancel() {
    if (!discard && changed) {
      setDiscard(true);
      return;
    }
    close();
  }

  async function save() {
    if (!opened || busy) return;
    let text = noteText;
    if (!noteMode) {
      const r = await app.link.run({ type: "job_draft", op: "write", ...draftFields(form!), base: opened.text, id: opened.id, date: opened.date, path: opened.path });
      if (!r.ok) return setErr(r.error || "");
      if (r.data.err) return setErr(r.data.err);
      text = r.data.text;
    }
    setBusy(true);
    setErr("");
    const r = await app.link.run({ type: "job_save", path: opened.path || undefined, text, based_on: opened.path ? opened.based_on : undefined });
    setBusy(false);
    if (r.ok) {
      app.toast(opened.path ? "Job saved" : "Job created");
      close();
      return;
    }
    if (r.error === STALE) setStale(true);
    else setErr(r.error || "That did not work");
  }

  async function mode() {
    if (!noteMode) {
      setNoteText(preview.text || opened?.text || "");
      setNoteMode(true);
      setErr("");
      return;
    }
    const r = await app.link.run({ type: "job_draft", op: "read", text: noteText, path: opened?.path ?? "" });
    if (!r.ok) return setErr(r.error || "");
    if (!r.data.form) return setErr(r.data.form_err);
    setOpened({ ...opened!, text: noteText });
    setForm(r.data.form);
    setCustomModel(false);
    setCustomHandoffModel(false);
    if (r.data.owners) setOwners(r.data.owners);
    setNoteMode(false);
    setErr("");
  }

  async function reload() {
    if (!reloadArmed && changed) {
      setReloadArmed(true);
      return;
    }
    await load();
  }

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        cancel();
      } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        if (tab !== "history") save(); // Run history has nothing to save
      }
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  });

  const set = (k: keyof Form, v: string) => {
    setForm((f) => (f ? { ...f, [k]: v } : f));
    setDiscard(false);
    setErr(""); // the last Save's refusal: the form changed, what it would refuse now is the preview's
  };
  const edit = !!opened?.path;
  const msg = discard
    ? "Discard your changes? Cancel or Esc again discards them"
    : reloadArmed
      ? "Discard your changes and load the new version? Reload again loads it"
      : stale
        ? "This job's note changed on disk since you opened it. Reload reads it again (your changes here go)"
        : err || (noteMode ? noteErr : preview.err);
  const foot = msg || (edit ? "Save rewrites the note's settings, title and the steps you changed; the rest stays" : "Create writes the job's note in the jobs folder");
  const narrow = app.phone;
  const history = edit && tab === "history";
  // the Advanced settings a newer core carries (an older one: hours and limits only)
  const extra = form?.enabled !== undefined;
  const warnings = noteMode ? [] : (preview.warnings ?? []);

  const { base: modelBase, thinking: curThinking } = splitJobModel(form?.model ?? "");
  const modelKnown = modelBase === "" || models.some((m) => m.id === modelBase);
  const selectModelValue = customModel ? CUSTOM_MODEL : modelBase;
  const thinkingList = THINKING_CHIPS.filter(([v]) => v !== "minimal" || curThinking === "minimal");
  // the handoff's sessions' model: the same list (and Custom…) as Model's
  const handoffModel = (form?.handoff_model ?? "").trim();
  const handoffModelKnown = handoffModel === "" || models.some((m) => m.id === handoffModel);
  // the script and the handoff's fields (a core that sends none: they stay the note's)
  const handoffFields = form?.handoff !== undefined;
  // the steps as a list (a core that sends none: the Prompt, and the script and handoff fields)
  const steps = Array.isArray(form?.steps) ? form!.steps : null;
  // (from the form as it is then: two edits before a redraw both land)
  const setSteps = (next: (list: JobStep[]) => JobStep[]) => {
    setForm((f) => (f ? { ...f, steps: next(f.steps ?? []) } : f));
    setDiscard(false);
    setErr("");
  };
  const editStep = (i: number, k: "name" | "text", v: string) => setSteps((list) => list.map((st, j) => (j === i ? { ...st, [k]: v } : st)));
  function addStep(kind: JobStep["kind"]) {
    const r = stepAdd(steps ?? [], kind);
    if (r.at < 0) return setErr(`at most ${STEPS_MAX} steps`);
    setSteps(() => r.steps);
  }

  function pickOwner(value: string) {
    const found = owners.find((o) => o.value === value);
    if (!found || !form) return;
    setForm({ ...form, for_project: found.value, folder: found.folder });
    setDiscard(false);
  }

  function pickModel(value: string) {
    if (value === CUSTOM_MODEL) {
      setCustomModel(true);
      window.setTimeout(() => customModelField.current?.focus(), 0);
      return;
    }
    setCustomModel(false);
    if (!value) {
      set("model", "");
      return;
    }
    set("model", joinJobModel(value, curThinking));
  }

  function pickThinking(lvl: string) {
    if (!modelBase) return;
    set("model", joinJobModel(modelBase, lvl));
  }

  return (
    <div class="scrim job-scrim">
      <div class={"job-sheet" + (narrow ? " phone" : "")} role="dialog" aria-label={edit ? "Edit job" : "New job"}>
        <div class="job-head">
          <span class="job-title">{edit ? "Edit job" : "New job"}</span>
          {edit ? <span class="muted small job-path">{opened!.shown}</span> : null}
          <span class="spacer" />
          {edit ? (
            <div class="segmented small job-tabs" role="tablist" aria-label="Job">
              <button type="button" role="tab" aria-selected={history ? "false" : "true"} class={history ? "" : "on"} onClick={() => setTab("form")}>
                Job
              </button>
              <button type="button" role="tab" aria-selected={history ? "true" : "false"} class={history ? "on" : ""} onClick={() => setTab("history")}>
                Run history
              </button>
            </div>
          ) : null}
          {!noteMode && !history ? (
            <button type="button" class={"chip" + (showNote ? " on" : "")} aria-pressed={showNote} onClick={() => setShowNote(!showNote)}>
              Preview note
            </button>
          ) : null}
        </div>
        <div class={"job-body" + (showNote && !narrow && !history ? " with-preview" : "")}>
          {history ? (
            <JobHistory job={want.job} />
          ) : !form ? (
            <p class="empty">Reading the job…</p>
          ) : noteMode ? (
            <textarea class="field job-note-edit" spellcheck={false} value={noteText} onInput={(e) => { setNoteText((e.target as HTMLTextAreaElement).value); setDiscard(false); }} aria-label="Note" />
          ) : (
            <>
              {!narrow || !showNote ? (
                <div class="job-form">
                  <Field label="Name">
                    <input ref={nameField} class="field" type="text" value={form.name} placeholder={HINTS.name} onInput={(e) => set("name", (e.target as HTMLInputElement).value)} />
                  </Field>
                  <Field label="Project">
                    <select class="field job-select" value={form.for_project} aria-label="Project" onChange={(e) => pickOwner((e.target as HTMLSelectElement).value)}>
                      {owners.map((o) => (
                        <option key={o.value} value={o.value}>
                          {o.label} ({o.folder})
                        </option>
                      ))}
                    </select>
                  </Field>
                  <Field label="Schedule">
                    <div class="job-col">
                      <Chips list={PRESETS} on={form.preset} pick={(v) => set("preset", v)} />
                      {form.preset === "every_hours" ? (
                        <div class="job-inline">
                          <input class="field job-short" type="text" inputMode="numeric" value={form.every_n} placeholder={HINTS.every_n} onInput={(e) => set("every_n", (e.target as HTMLInputElement).value)} aria-label="Every" />
                          <span class="muted small">hours</span>
                        </div>
                      ) : form.preset === "daily" || form.preset === "weekdays" ? (
                        <div class="job-inline">
                          <span class="muted small">at</span>
                          <input class="field job-short" type="text" value={form.at} placeholder={HINTS.at} onInput={(e) => set("at", (e.target as HTMLInputElement).value)} aria-label="At" />
                        </div>
                      ) : form.preset === "custom" ? (
                        <input class="field mono" type="text" value={form.custom} placeholder={HINTS.custom} spellcheck={false} onInput={(e) => set("custom", (e.target as HTMLInputElement).value)} aria-label="Schedule" />
                      ) : null}
                      <div class={"small" + (preview.next_ok ? " muted" : " error-ink")}>{preview.next}</div>
                    </div>
                  </Field>
                  <Field label="Model">
                    <div class="job-col">
                      <select class="field job-select" value={selectModelValue} aria-label="Model" onChange={(e) => pickModel((e.target as HTMLSelectElement).value)}>
                        <option value="">{defaultModel ? `pi's default (${defaultModel})` : "pi's default"}</option>
                        {models.map((m) => (
                          <option key={m.id} value={m.id}>
                            {m.id}
                          </option>
                        ))}
                        {!modelKnown && !customModel ? <option value={modelBase}>{modelBase}</option> : null}
                        <option value={CUSTOM_MODEL}>Custom…</option>
                      </select>
                      {customModel ? (
                        <input
                          ref={customModelField}
                          class="field"
                          type="text"
                          value={form.model}
                          placeholder={HINTS.model}
                          spellcheck={false}
                          aria-label="Custom model"
                          onInput={(e) => set("model", (e.target as HTMLInputElement).value)}
                        />
                      ) : null}
                    </div>
                  </Field>
                  <Field label="Thinking">
                    {!modelBase ? (
                      <div class="job-thinking-hint muted small">Choose a model to set thinking</div>
                    ) : (
                      <Chips list={thinkingList} on={curThinking} pick={pickThinking} />
                    )}
                  </Field>
                  {steps ? (
                    <Field label="Steps">
                      <div class="job-col job-steps">
                        {steps.map((st, i) => (
                          <div class="job-step" key={i} role="group" aria-label={`Step ${i + 1}`}>
                            <div class="job-step-head">
                              <span class="job-step-title">
                                {i + 1}. {STEP_KINDS.find(([k]) => k === st.kind)?.[1] ?? st.kind}
                              </span>
                              <input class="field job-step-name" type="text" value={st.name} placeholder="Name (optional)" spellcheck={false} aria-label={`Step ${i + 1} name`} onInput={(e) => editStep(i, "name", (e.target as HTMLInputElement).value)} />
                              <span class="spacer" />
                              {i > 0 ? (
                                <button type="button" class="btn small" title="Move this step up (steps run top to bottom)" onClick={() => setSteps((list) => stepMove(list, i, -1))}>
                                  Up
                                </button>
                              ) : null}
                              {i + 1 < steps.length ? (
                                <button type="button" class="btn small" title="Move this step down" onClick={() => setSteps((list) => stepMove(list, i, 1))}>
                                  Down
                                </button>
                              ) : null}
                              <button type="button" class="btn small" title="Remove this step" onClick={() => setSteps((list) => stepRemove(list, i))}>
                                Remove
                              </button>
                            </div>
                            <textarea
                              class={"field job-step-text" + (st.kind === "script" ? " mono job-check" : st.kind === "handoff" ? " job-handoff" : " job-prompt-step")}
                              rows={st.kind === "script" ? 3 : st.kind === "handoff" ? 4 : 6}
                              value={st.text}
                              placeholder={HINTS[`step:${st.kind}`]}
                              spellcheck={st.kind !== "script"}
                              aria-label={`Step ${i + 1} text`}
                              onInput={(e) => editStep(i, "text", (e.target as HTMLTextAreaElement).value)}
                            />
                            {preview.hints?.[i] ? <div class="job-hint">{preview.hints[i]}</div> : null}
                          </div>
                        ))}
                        <div class="job-chips job-step-add">
                          {STEP_KINDS.map(([k, label]) => (
                            <button type="button" class="chip" onClick={() => addStep(k)}>
                              + {label}
                            </button>
                          ))}
                        </div>
                        {warnings.length ? (
                          <div class="job-warnings job-step-warnings" role="status">
                            {warnings.map((w) => (
                              <div class="job-hint waiting-ink">⚠ {w}</div>
                            ))}
                          </div>
                        ) : null}
                      </div>
                    </Field>
                  ) : (
                    <Field label="Prompt">
                      <textarea class="field job-prompt" rows={10} value={form.prompt} placeholder={HINTS.prompt} onInput={(e) => set("prompt", (e.target as HTMLTextAreaElement).value)} />
                    </Field>
                  )}
                  <Field label="Access">
                    <Chips list={ACCESS} on={form.access} pick={(v) => set("access", v)} />
                  </Field>
                  <Field label="Notify">
                    <Chips list={NOTIFY.map((n) => [n, n])} on={form.notify} pick={(v) => set("notify", v)} />
                  </Field>
                  <button type="button" class="job-advanced" aria-expanded={advanced} onClick={() => setAdvanced(!advanced)}>
                    <Icon name={advanced ? "chevron-down" : "chevron-right"} size={12} />
                    {steps ? "Advanced: enabled, folder, touches, worktree, the scripts' and handoff's settings, hours, limits" : handoffFields ? "Advanced: enabled, folder, touches, worktree, script, handoff, hours, limits" : extra ? "Advanced: enabled, folder, touches, worktree, script, hours, limits" : "Advanced: hours, limits"}
                  </button>
                  {advanced && extra ? (
                    <>
                      <Field label="Enabled">
                        {edit ? (
                          <>
                            <Chips list={ENABLED} on={form.enabled ?? "true"} pick={(v) => set("enabled", v)} />
                            <div class="job-hint">Off: it does not run on its schedule. Run now still runs it for you.</div>
                          </>
                        ) : (
                          // a new job: Create always writes enabled: true (the core's rule), so Off is not offered here
                          <>
                            <div class="job-chips" role="radiogroup" aria-label="Enabled">
                              <button type="button" role="radio" aria-checked="true" class="chip on">
                                On
                              </button>
                              <button type="button" role="radio" aria-checked="false" class="chip" disabled title="A new job is created enabled: turn it off after Create (Disable in its menu, or Edit)">
                                Off
                              </button>
                            </div>
                            <div class="job-hint">A new job is always created enabled. To keep it from running on its schedule, turn it off after Create: Disable in the job's menu, or Edit.</div>
                          </>
                        )}
                      </Field>
                      <Field label="Folder">
                        <input class="field mono" type="text" value={form.folder} placeholder={HINTS.folder} spellcheck={false} aria-label="Folder" onInput={(e) => set("folder", (e.target as HTMLInputElement).value)} />
                        <div class="job-hint">Where the job runs: ~/… or an absolute path. Choosing a project above sets it to that project's folder.</div>
                      </Field>
                      <Field label="Touches">
                        <input class="field mono" type="text" value={form.touches ?? ""} placeholder={HINTS.touches} spellcheck={false} aria-label="Touches" onInput={(e) => set("touches", (e.target as HTMLInputElement).value)} />
                        <div class="job-hint">The paths the job changes, comma-separated (one holding a comma in double quotes). Kept in the note; empty: no touches line.</div>
                      </Field>
                      <Field label="Worktree">
                        <div class="job-chips" role="radiogroup" aria-label="Worktree">
                          {WORKTREE.map(([v, label]) => {
                            const on = v === (form.worktree ?? "");
                            // On is not offered: the core refuses a note that says worktree: true (it stays pickable only to move off it)
                            const unsupported = v === "true" && !on;
                            return (
                              <button type="button" role="radio" aria-checked={on ? "true" : "false"} class={"chip" + (on ? " on" : "")} disabled={unsupported} title={v === "true" ? "Not supported yet: a job whose note says worktree: true does not run" : undefined} onClick={() => set("worktree", v)}>
                                {label}
                              </button>
                            );
                          })}
                        </div>
                        <div class={"job-hint" + (form.worktree === "true" ? " error-ink" : "")}>
                          {form.worktree === "true"
                            ? "This note says worktree: true, which Deckhand does not support yet: the job cannot be saved or run until it is Off or Not set."
                            : "Running in a worktree of its own is not supported yet, so On cannot be chosen. Off and Not set run in the folder itself."}
                        </div>
                      </Field>
                      {steps ? null : (
                        <Field label="Script">
                          <textarea class="field mono job-check" rows={3} value={form.check ?? ""} placeholder={HINTS.check} spellcheck={false} aria-label="Script" onInput={(e) => set("check", (e.target as HTMLTextAreaElement).value)} />
                          <div class="job-hint">Saved in the note's ## Script section. Deckhand runs it before pi; pi runs only when its output changed (see the guide).</div>
                        </Field>
                      )}
                      {handoffFields ? (
                        <>
                          <Field label="Script timeout">
                            <input class="field" type="text" value={form.script_timeout ?? ""} placeholder={HINTS.script_timeout} spellcheck={false} aria-label="Script timeout" onInput={(e) => set("script_timeout", (e.target as HTMLInputElement).value)} />
                          </Field>
                          <Field label="Script env">
                            <input class="field mono" type="text" value={form.script_env ?? ""} placeholder={HINTS.script_env} spellcheck={false} autoComplete="off" aria-label="Script env" onInput={(e) => set("script_env", (e.target as HTMLInputElement).value)} />
                            <div class="job-hint">Variable names only: the script gets their values from Deckhand's environment. Values are never saved in the note, sent here or shown.</div>
                          </Field>
                          {steps ? null : (
                            <Field label="Handoff">
                              <textarea class="field job-handoff" rows={4} value={form.handoff ?? ""} placeholder={HINTS.handoff} aria-label="Handoff" onInput={(e) => set("handoff", (e.target as HTMLTextAreaElement).value)} />
                              <div class="job-hint">
                                One pi session per item, each with this prompt. It can say <code>{"{key}"}</code> <code>{"{folder}"}</code> <code>{"{title}"}</code> <code>{"{item_file}"}</code>.
                              </div>
                            </Field>
                          )}
                          <Field label="Max sessions">
                            <input class="field job-short" type="text" inputMode="numeric" value={form.max_sessions ?? ""} placeholder={HINTS.max_sessions} aria-label="Max sessions" onInput={(e) => set("max_sessions", (e.target as HTMLInputElement).value)} />
                          </Field>
                          <Field label="Handoff model">
                            <div class="job-col">
                              <select
                                class="field job-select"
                                value={customHandoffModel ? CUSTOM_MODEL : handoffModel}
                                aria-label="Handoff model"
                                onChange={(e) => {
                                  const v = (e.target as HTMLSelectElement).value;
                                  setCustomHandoffModel(v === CUSTOM_MODEL);
                                  if (v !== CUSTOM_MODEL) set("handoff_model", v);
                                }}
                              >
                                <option value="">{defaultModel ? `pi's default (${defaultModel})` : "pi's default"}</option>
                                {models.map((m) => (
                                  <option key={m.id} value={m.id}>
                                    {m.id}
                                  </option>
                                ))}
                                {!handoffModelKnown && !customHandoffModel ? <option value={handoffModel}>{handoffModel}</option> : null}
                                <option value={CUSTOM_MODEL}>Custom…</option>
                              </select>
                              {customHandoffModel ? (
                                <input class="field" type="text" value={form.handoff_model ?? ""} placeholder={HINTS.model} spellcheck={false} aria-label="Custom handoff model" onInput={(e) => set("handoff_model", (e.target as HTMLInputElement).value)} />
                              ) : null}
                            </div>
                          </Field>
                        </>
                      ) : null}
                    </>
                  ) : null}
                  {advanced
                    ? ADVANCED.map(([k, label]) => (
                        <Field label={label}>
                          <input class="field" type="text" value={form[k]} placeholder={HINTS[k]} spellcheck={false} onInput={(e) => set(k, (e.target as HTMLInputElement).value)} />
                        </Field>
                      ))
                    : null}
                  {!steps && warnings.length ? (
                    <div class="job-warnings" role="status">
                      {warnings.map((w) => (
                        <div class="job-hint waiting-ink">⚠ {w}</div>
                      ))}
                    </div>
                  ) : null}
                </div>
              ) : null}
              {showNote ? <pre class="job-preview" aria-label="The note">{preview.text}</pre> : null}
            </>
          )}
        </div>
        <div class="job-foot">
          {history ? null : (
            <button type="button" class="btn" onClick={mode} disabled={!form}>
              {noteMode ? "Back to form" : "Edit as note"}
            </button>
          )}
          <div class={"job-msg small" + (msg ? " error-ink" : " muted")}>{history && !msg ? "The runs Deckhand kept for this job, newest first" : foot}</div>
          <div class="job-btns">
            {stale ? (
              <button type="button" class="btn" onClick={reload}>
                Reload
              </button>
            ) : null}
            <button type="button" class="btn" onClick={cancel}>
              {discard ? "Discard" : history && !changed ? "Close" : "Cancel"}
            </button>
            {history ? null : (
              <button type="button" class="btn primary" onClick={save} disabled={!form || busy}>
                {edit ? "Save" : "Create"}
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

// A job's runs (job_runs): read when the tab shows, and again on Refresh. A refusal is said here,
// with Try again; nothing is changed by looking (a run is marked read from its report, or Mark read).
const RUNS_SHOWN = 30;
function JobHistory({ job }: { job: string }) {
  const app = useApp();
  const [runs, setRuns] = useState<JobRun[] | null>(null);
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const seq = useRef(0);
  const load = async () => {
    const n = ++seq.current;
    setBusy(true);
    setErr("");
    const r = await app.link.run({ type: "job_runs", job, limit: RUNS_SHOWN });
    if (n !== seq.current) return;
    setBusy(false);
    if (!r.ok) return setErr(r.error === "not connected" ? "Not connected: try again once the page is back" : r.error || "Could not read the runs");
    setRuns(jobRuns(r.data));
  };
  useEffect(() => {
    load();
    return () => {
      seq.current++;
    };
  }, [job]);
  return (
    <div class="job-history" role="tabpanel" aria-label="Run history">
      <div class="job-history-head">
        <span class="muted small">{runs ? (runs.length ? `${runs.length}${runs.length >= RUNS_SHOWN ? "+" : ""} ${runs.length === 1 ? "run" : "runs"}` : "No runs yet") : busy ? "Reading the runs…" : ""}</span>
        <span class="spacer" />
        <button type="button" class="btn small" disabled={busy} onClick={load}>
          {busy ? "Refreshing…" : "Refresh"}
        </button>
      </div>
      {err ? (
        <div class="job-history-err" role="alert">
          <span>{err}</span>
          <button type="button" class="btn small" onClick={load}>
            Try again
          </button>
        </div>
      ) : null}
      {runs && !runs.length && !err ? <p class="empty">This job has not run yet. Run now (in the Jobs tab) starts it; its schedule does when it is due.</p> : null}
      {runs?.map((r) => (
        <div class={"job-run-row" + (r.read ? "" : " unread")} key={r.run}>
          <div class="job-run-top">
            <span class="job-run-status">
              {statusIcon(r.status)} {r.status.replaceAll("_", " ")}
            </span>
            <span class="job-run-when">{runWhen(r.started || r.scheduled_at)}</span>
            <span class="spacer" />
            <span class="job-run-meta">{[runDuration(r), costText(r.cost), r.turns > 0 ? `${r.turns} turn${r.turns === 1 ? "" : "s"}` : "", r.tokens > 0 ? `${tokensText(r.tokens)} tok` : "", r.exit ? `exit ${r.exit}` : ""].filter(Boolean).join(" · ")}</span>
            {r.read ? null : <span class="jobs-unread-dot" title="Unread" aria-label="Unread" />}
          </div>
          {r.headline ? <div class="job-run-headline">{r.headline}</div> : null}
          {r.needs_you.map((n) => (
            <div class="job-run-needs waiting-ink">• {n}</div>
          ))}
          {r.blocked > 0 ? <div class="job-run-needs muted">{r.blocked} blocked {r.blocked === 1 ? "command" : "commands"}</div> : null}
        </div>
      ))}
    </div>
  );
}

function Field({ label, children }: { label: string; children: any }) {
  return (
    <div class="job-field">
      <div class="job-label">{label}</div>
      <div class="job-ctl">{children}</div>
    </div>
  );
}

function Chips({ list, on, pick }: { list: [string, string][]; on: string; pick: (v: string) => void }) {
  return (
    <div class="job-chips" role="radiogroup">
      {list.map(([v, label]) => (
        <button type="button" role="radio" aria-checked={v === on} class={"chip" + (v === on ? " on" : "")} onClick={() => pick(v)}>
          {label}
        </button>
      ))}
    </div>
  );
}
