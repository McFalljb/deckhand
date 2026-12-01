// The job sheet (src/ui_job_sheet.odin): New job and Edit job as a form that writes the job's
// note. The core reads the note into the form, writes the form into the note and checks it
// (job_draft: src/core/web_jobs.odin, the window's own procs), so the preview, the next run and
// every message are the window's. Create and Save are job_save, as the window's sheet sends them.
//
//   main:  Name; Project (dropdown); Schedule; Model (dropdown + custom) & Thinking chips;
//          Prompt (roomy full-width textarea); Access; Notify; Advanced (folded: hours, limits).
//   right: optional live Markdown preview toggled by "Preview note" (hidden by default).
//
// "Edit as note" turns the sheet into the note's text, editable; "Back to form" reads it into the
// form again (it stays a note while the text does not read). Esc or Cancel closes it and changes
// nothing; with changes it asks first ("Discard your changes?").

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp, type App } from "./ctx.ts";
import { Icon } from "./icons.tsx";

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

const HINTS: Record<string, string> = {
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
const ADVANCED: [keyof Form, string][] = [
  ["hours", "Hours"],
  ["max_cost", "Max cost"],
  ["timeout", "Timeout"],
  ["max_turns", "Max turns"],
];
const STALE = "the note changed on disk since you opened it";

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
export async function openJobSheet(app: App, job: string, for_project = "") {
  const r = await app.link.run({ type: "job_draft", op: "open", job, for_project });
  if (!r.ok) {
    app.toast(r.error || "Could not open the job", true);
    return;
  }
  app.setOverlay({ job: { job, for_project, data: r.data } });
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
  const [noteMode, setNoteMode] = useState(false);
  const [noteText, setNoteText] = useState("");
  const [showNote, setShowNote] = useState(false);
  const [advanced, setAdvanced] = useState(false);
  const [preview, setPreview] = useState({ text: "", err: "", next: "", next_ok: true });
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
    setShowNote(false);
    setAdvanced(!!(d.form.hours || d.form.max_cost || d.form.timeout || d.form.max_turns));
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
      const r = await app.link.run({ type: "job_draft", op: "write", ...form, base: opened.text, id: opened.id, date: opened.date, path: opened.path });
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
      const r = await app.link.run({ type: "job_draft", op: "write", ...form, base: opened.text, id: opened.id, date: opened.date, path: opened.path });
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
        save();
      }
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  });

  const set = (k: keyof Form, v: string) => {
    setForm((f) => (f ? { ...f, [k]: v } : f));
    setDiscard(false);
  };
  const edit = !!opened?.path;
  const msg = discard
    ? "Discard your changes? Cancel or Esc again discards them"
    : reloadArmed
      ? "Discard your changes and load the new version? Reload again loads it"
      : stale
        ? "This job's note changed on disk since you opened it. Reload reads it again (your changes here go)"
        : err || (noteMode ? noteErr : preview.err);
  const foot = msg || (edit ? "Save rewrites the note's settings, title and prompt; the rest stays" : "Create writes the job's note in the jobs folder");
  const narrow = app.phone;

  const { base: modelBase, thinking: curThinking } = splitJobModel(form?.model ?? "");
  const modelKnown = modelBase === "" || models.some((m) => m.id === modelBase);
  const selectModelValue = customModel ? CUSTOM_MODEL : modelBase;
  const thinkingList = THINKING_CHIPS.filter(([v]) => v !== "minimal" || curThinking === "minimal");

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
          {!noteMode ? (
            <button type="button" class={"chip" + (showNote ? " on" : "")} aria-pressed={showNote} onClick={() => setShowNote(!showNote)}>
              Preview note
            </button>
          ) : null}
        </div>
        <div class={"job-body" + (showNote && !narrow ? " with-preview" : "")}>
          {!form ? (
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
                  <Field label="Prompt">
                    <textarea class="field job-prompt" rows={10} value={form.prompt} placeholder={HINTS.prompt} onInput={(e) => set("prompt", (e.target as HTMLTextAreaElement).value)} />
                  </Field>
                  <Field label="Access">
                    <Chips list={ACCESS} on={form.access} pick={(v) => set("access", v)} />
                  </Field>
                  <Field label="Notify">
                    <Chips list={NOTIFY.map((n) => [n, n])} on={form.notify} pick={(v) => set("notify", v)} />
                  </Field>
                  <button type="button" class="job-advanced" aria-expanded={advanced} onClick={() => setAdvanced(!advanced)}>
                    <Icon name={advanced ? "chevron-down" : "chevron-right"} size={12} />
                    Advanced: hours, limits
                  </button>
                  {advanced
                    ? ADVANCED.map(([k, label]) => (
                        <Field label={label}>
                          <input class="field" type="text" value={form[k]} placeholder={HINTS[k]} spellcheck={false} onInput={(e) => set(k, (e.target as HTMLInputElement).value)} />
                        </Field>
                      ))
                    : null}
                </div>
              ) : null}
              {showNote ? <pre class="job-preview" aria-label="The note">{preview.text}</pre> : null}
            </>
          )}
        </div>
        <div class="job-foot">
          <button type="button" class="btn" onClick={mode} disabled={!form}>
            {noteMode ? "Back to form" : "Edit as note"}
          </button>
          <div class={"job-msg small" + (msg ? " error-ink" : " muted")}>{foot}</div>
          <div class="job-btns">
            {stale ? (
              <button type="button" class="btn" onClick={reload}>
                Reload
              </button>
            ) : null}
            <button type="button" class="btn" onClick={cancel}>
              {discard ? "Discard" : "Cancel"}
            </button>
            <button type="button" class="btn primary" onClick={save} disabled={!form || busy}>
              {edit ? "Save" : "Create"}
            </button>
          </div>
        </div>
      </div>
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
