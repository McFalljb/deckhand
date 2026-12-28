// The form that writes a job: a new one in a dialog, or the note of one there is, in the place of its
// details. What is in it and what becomes of that is here; editor.js draws it.

import { CodeEditorState, InputState, OverlayState, SelectState } from "deckhand-ui";
import { setUi, store, toast } from "deckhand";
import { ask } from "./ask.js";
import { dialog, inline } from "./editor.js";
import { BLANK, KEYS, formErrors, newId, newNote, newStep, noteHash, readNote, sameSteps, writeNote } from "./note.js";
import { movable, moved, nameless, placeOf } from "./steps.js";

const TIMES = [["manual", "Only when I run it"], ["0 * * * *", "Every hour"], ["every 2h", "Every 2 hours"], ["0 7 * * *", "Every day at 07:00"], ["0 7 * * 1-5", "Weekdays at 07:00"], ["", "Another schedule"]];
const OWNERS = [["none", "Standalone"], ["atlas", "Atlas"], ["chats", "Chats"]];
const ACCESS = [["read", "Read only"], ["full", "Full"]];
const NOTIFY = [["always", "Always"], ["attention", "Needs attention"], ["never", "Never"]];
const STALE = "the note changed on disk";
/** What each step's empty editor asks for. @type {Record<import("./steps.js").Kind, string>} */
const ASKS = { script: "gh pr list", prompt: "Write a prompt…", "follow-up": "Write a follow-up…", handoff: "Write instructions…" };
/** The settings that are typed, and what an empty one shows. */
const TYPED = {
  schedule: "every 30m, 0 7 * * 1-5 or manual", hours: "07-22", folder: "Its owner’s folder", touches: "src/, docs/", worktree: "", model: "pi default", timeout: "Default", max_turns: "Default", max_cost: "No limit",
  script_timeout: "5m", script_env: "GH_TOKEN", max_sessions: "5", handoff_model: "pi default",
};

const tell = (why) => toast(why, "danger");
/** Whether two forms say the same. */
const same = (a, b) => Object.keys(a).every((key) => (key === "steps" ? sameSteps(a.steps, b.steps) : a[key] === b[key]));
const options = (state, list) => state.set_options(list.map(([value, label]) => ({ value, label })));

/**
 * A step in the form. `given`: the name it got here, for its place; `shown`: what its editor made of `was`.
 * @typedef {{ key: string, kind: import("./steps.js").Kind, from: number, was: string, given: string, shown: string, name: import("deckhand-ui").InputState, text: import("deckhand-ui").CodeEditorState }} Slot
 */

export class JobForm {
  /**
   * @param {import("gpui-kit").Context} cx
   * @param {(id: string, cx: import("gpui-kit").Context) => void} saved
   * @param {(cx: import("gpui-kit").Context) => void} closed  the dialog of a new job
   * @param {() => void} stopped  the edit in place
   * @param {() => void} overview  bring the draft back from Runs before revealing a field
   */
  constructor(cx, saved, closed, stopped, overview) {
    this.cx = cx;
    this.keys = cx.focus_handle();
    this.saved = saved;
    this.closed = closed;
    this.stopped = stopped;
    this.overview = overview;
    this.turn = 0; // of what was begun last: an answer to anything before it is of a draft that is gone
    this.overlay = OverlayState.new("modal"); // of a new job
    this.editing = ""; // the job whose note is edited in place, as the list keys it
    // {id, path, text, hash} of the job that is edited, `made` when this form made it. `text` is what the form
    // was filled with, and every save is written from it: a step is of the same section of it for as long as the
    // form is open, also when a save went without it. `hash` is of what its file has now.
    this.note = null;
    this.id = ""; // what a new job will have, the same at every try: the core writes no second note with it
    this.projects = [];
    this.first = /** @type {Record<string, any>} */ ({ ...BLANK });
    this.enabled = "true";
    this.tried = false;
    this.sending = false;
    this.refusal = "";

    /** The steps as they are now, from top to bottom, each with fields of its own. @type {Slot[]} */
    this.steps = [];
    this.made = 0; // how many there were: each has its own key
    this.at = ""; // the step that is shown, by its key; "" for the settings
    this.folded = false; // scan the draft without leaving it
    this.adding = false; // whether the kinds of steps are offered
    /** @type {{ step: Slot, at: number } | null} */
    this.removed = null; // the last one that was, while it can come back

    this.name = InputState.new("Name the job");
    /** @type {Record<string, import("deckhand-ui").InputState>} */
    this.typed = Object.fromEntries(Object.entries(TYPED).map(([key, placeholder]) => [key, InputState.new(placeholder)]));
    this.time = SelectState.new(...split(TIMES), "manual");
    this.custom = false; // whether the schedule is typed
    this.owner = SelectState.new(...split(OWNERS), "none");
    this.access = SelectState.new(...split(ACCESS), "read");
    this.notify = SelectState.new(...split(NOTIFY), "always");
    for (const state of [this.name, ...Object.values(this.typed)]) state.on("change", (_, cx) => this.changed(cx));
    this.told = ""; // what the window knows: nothing, or nothing any more (Shell::replace, for one that went)
  }

  /**
   * Tells the window (`JobForm`, window/src/app.rs) whether a form is open and has something to lose: it
   * asks before it closes, and the core is told so. Not at once: the store may be in the middle of a change.
   * The window writes there too, that the draft was given up for a quit: any change of the form ends that.
   */
  tell() {
    this.told = this.is_open() ? `${this.editing ? "edit" : "new"}${this.sending || this.dirty() ? " unsaved" : ""}` : "";
    Promise.resolve().then(() => (store.getState().ui.job_form ?? "") !== this.told && setUi({ job_form: this.told || null }));
  }

  /** @returns {Record<string, any>} */
  values() {
    const steps = this.steps.map(({ key, kind, from, was, name, text, shown }) => ({ key, kind, from, was, name: name.value(), text: text.value() === shown ? was : text.value() }));
    const typed = Object.fromEntries(Object.entries(this.typed).map(([key, state]) => [key, state.value()]));
    return { ...typed, name: this.name.value(), steps, enabled: this.enabled, for_project: this.owner.value() ?? "", access: this.access.value() ?? "", notify: this.notify.value() ?? "" };
  }

  dirty() {
    return !same(this.values(), this.first);
  }

  /** Whether to end the edit in place loses something: a change, or what becomes of a save on its way. */
  unsaved() {
    return this.editing !== "" && (this.sending || this.dirty());
  }

  changed(cx) {
    this.overlay.set_dirty(this.dirty());
    this.tell();
    cx.notify();
  }

  /** Puts `form` in the fields: what it holds is then nothing to lose. */
  fill(form) {
    this.clear();
    Object.assign(this, { first: form, enabled: form.enabled, tried: false, sending: false, refusal: "", custom: !TIMES.some(([value]) => value && value === form.schedule) });
    this.steps = form.steps.map((step) => this.slot(step));
    this.at = this.steps[0]?.key ?? "";
    this.adding = this.steps.length === 0;
    // a note can say something else than what is offered: an owner by another name, or one that is gone
    const offer = (state, list, value) => {
      options(state, list.some(([one]) => one === value) ? list : [[value, value || "Not set"], ...list]);
      state.set_value(value);
    };
    offer(this.owner, [...OWNERS, ...this.projects], form.for_project);
    offer(this.access, ACCESS, form.access);
    offer(this.notify, NOTIFY, form.notify);
    this.time.set_value(this.custom ? "" : form.schedule);
    this.name.set_value(form.name);
    for (const [key, state] of Object.entries(this.typed)) state.set_value(form[key]);
    this.overlay.set_dirty(false);
    this.tell();
  }

  // ---- its steps ----

  /** @param {import("./steps.js").Step} step @returns {Slot} */
  slot({ kind, name, text, from, was }) {
    const one = { key: `step-${++this.made}`, kind, from, was, given: "", name: InputState.new("Name (optional)", name), text: CodeEditorState.new(kind === "script" ? "bash" : "markdown", ASKS[kind], text), shown: "" };
    // what the editor makes of a text nobody touched is no change of it
    one.shown = one.text.value();
    for (const state of [one.name, one.text]) state.on("change", (_, cx) => this.changed(cx));
    return one;
  }

  /** Lets go of the fields of steps that are not there any more. */
  release(...steps) {
    for (const { name, text } of steps) for (const state of [name, text]) state.release();
  }
  clear() {
    this.release(...this.steps, ...(this.removed ? [this.removed.step] : []));
    Object.assign(this, { steps: [], removed: null, adding: false, folded: false, at: "" });
  }

  chosen() {
    return this.steps.findIndex(({ key }) => key === this.at);
  }

  toggle(cx, key) {
    if (this.folded || this.at !== key) return this.choose(cx, key);
    this.folded = true;
    this.keys.focus();
    cx.notify();
  }

  /** Shows a step, or the settings for "", with the keyboard in it. */
  choose(cx, key, part = "text") {
    if (this.editing) this.overview();
    this.at = key;
    this.folded = false;
    this.adding = false;
    const step = this.steps.find((one) => one.key === key);
    if (step) step[part === "name" ? "name" : "text"].focus();
    else this.keys.focus();
    cx.notify();
  }

  /** The steps are `steps` now. One gets a name when they would run in another order than this without it, and loses that name with the need for it. */
  arrange(cx, steps) {
    this.steps = steps;
    for (const one of steps) {
      if (one.given && one.name.value() === one.given) one.name.set_value("");
      one.given = "";
    }
    const key = nameless(this.values().steps)?.key;
    const one = steps.find((step) => step.key === key);
    if (one) one.name.set_value((one.given = "script"));
    this.changed(cx);
  }

  insert(cx, step, at) {
    this.arrange(cx, [...this.steps.slice(0, at), step, ...this.steps.slice(at)]);
    this.choose(cx, step.key);
  }

  /** @param {import("./steps.js").Kind} kind */
  add(cx, kind) {
    this.insert(cx, this.slot(newStep(kind)), placeOf(this.steps, kind));
  }

  duplicate(cx, at) {
    const { kind, text } = this.values().steps[at];
    this.insert(cx, this.slot(newStep(kind, text)), at + 1);
  }

  move(cx, at, by) {
    if (!movable(this.steps, at, by)) return;
    if (this.editing) this.overview();
    this.arrange(cx, moved(this.steps, at, by));
  }

  remove(cx, at) {
    if (this.removed) this.release(this.removed.step);
    this.removed = { step: this.steps[at], at };
    this.arrange(cx, this.steps.filter((_, i) => i !== at));
    this.choose(cx, (this.steps[at] ?? this.steps[at - 1])?.key ?? "");
    this.folded = this.adding = this.steps.length === 0;
  }

  /** Puts the step that was removed last back. */
  restore(cx) {
    const { step, at } = /** @type {{ step: Slot, at: number }} */ (this.removed);
    this.removed = null;
    this.insert(cx, step, Math.min(at, placeOf(this.steps, step.kind)));
  }

  /** The keys of the whole form: ⌘Return saves (⌘S is an editor tab's, also under this page), and ⌃⌥ with an arrow goes to the next step, or takes this one there with ⇧. */
  key({ keystroke }, cx) {
    const [, shift, way] = /^ctrl-alt-(shift-)?(up|down)$/.exec(keystroke) ?? [];
    if (!way && keystroke !== "cmd-enter") return;
    cx.stop_propagation();
    if (!way) return this.submit(cx);
    const [at, by] = [this.chosen(), way === "up" ? -1 : 1];
    if (shift) this.move(cx, at, by);
    else if (at + by < this.steps.length) this.choose(cx, this.steps[at + by]?.key ?? "");
  }

  /** Shows what is wrong first, the keyboard where it is put right. */
  showWrong(cx, errors) {
    if (errors.name) this.name.focus();
    else if (errors.steps) {
      const { at, part } = errors.steps[0];
      this.choose(cx, this.steps[at]?.key ?? "", part);
      this.folded = this.adding = at < 0;
    } else {
      this.choose(cx, "");
      const [key] = Object.keys(errors);
      if (key === "schedule") this.custom = true;
      this.typed[key]?.focus();
    }
    cx.notify();
  }

  /** Sends a command for what was begun last. Once something else is, or the form is closed, nobody hears its answer. */
  ask(cx, request, done, refused = tell) {
    const { turn } = this;
    ask(cx, request, (data, cx) => void (turn === this.turn && done(data, cx)), (why) => void (turn === this.turn && refused(why)));
  }

  /** Whether it is on screen, or keeps a draft for when its page is again. */
  is_open() {
    return this.overlay.is_open() || this.editing !== "";
  }

  /** Forgets a form that was asked for and is not there yet. */
  drop() {
    if (!this.is_open()) this.turn++;
  }

  /** Ends the edit in place, with what was typed: whoever calls this asked first. */
  stop() {
    if (this.overlay.is_open()) return;
    this.turn++;
    Object.assign(this, { editing: "", note: null, sending: false });
    this.clear();
    this.tell();
    this.stopped();
  }

  /** `projects`: each one's folder, name and id. `owner`: one of their folders, or of OWNERS. */
  create(projects, owner = "") {
    if (this.is_open()) return;
    this.turn++;
    Object.assign(this, { note: null, id: newId(), projects });
    this.fill({ ...BLANK, for_project: [...OWNERS, ...projects].some(([value]) => value === owner) ? owner : "none" });
    this.overlay.open();
    this.tell();
    this.name.focus();
  }

  /** Opens the note of a job of this Mac as it is on disk now, never what the list shows of it, at one of its steps. */
  edit(cx, job, projects, /** @type {number | "settings" | "add"} */ step = 0) {
    if (this.sending || this.is_open()) return;
    this.turn++;
    this.ask(cx, { type: "job_list" }, ({ jobs = [] }, cx) => {
      const found = jobs.find((one) => one.id === job.id);
      if (!found?.path) return tell("The job’s note is not there any more.");
      this.read(
        cx,
        { id: job.id, path: found.path },
        (note, form, cx) => {
          const own = projects.find(([, , id]) => id === job.owner_project);
          this.note = note;
          this.projects = projects.map((one) => (one === own && form.for_project ? [form.for_project, own[1]] : one));
          this.fill(form);
          this.editing = `0:${job.id}`;
          this.tell();
          this.choose(cx, typeof step === "number" ? (this.steps[step] ?? this.steps[0])?.key ?? "" : "");
          this.folded = this.adding = step === "add" || this.steps.length === 0;
        },
        tell,
      );
    });
  }

  /** `done` hears a note as its file is now, and its form. */
  read(cx, { id, path }, done, refused) {
    const open = (cx, then) =>
      this.ask(cx, { type: "doc_open", path }, (doc, cx) => (doc.dirty ? refused("The note has unsaved changes in an editor tab. Save or close it first.") : then(doc, cx)), refused);
    // the core answers with the text it read when the note was first opened, until it is told to look again
    open(cx, ({ doc_id }, cx) =>
      this.ask(
        cx,
        { type: "doc_reload", doc_id },
        (_, cx) =>
          open(cx, ({ text }, cx) => {
            const { form, error } = readNote(text);
            if (error) return refused(error);
            done({ id, path, text, hash: noteHash(text) }, form, cx);
          }),
        refused,
      ),
    );
  }

  submit(cx) {
    if (this.sending) return;
    if (this.editing) this.overview();
    const form = this.values();
    this.tried = true;
    this.refusal = "";
    const errors = formErrors(form);
    if (Object.keys(errors).length > 0) return this.showWrong(cx, errors);
    this.turn++;
    this.sending = true;
    this.tell();
    const refused = (why) => {
      this.sending = false;
      this.tell();
      this.refusal = why;
      if (this.editing) this.overview();
      // the core says which step or setting it means
      const step = form.steps[Number(/^step (\d+)\b/i.exec(why)?.[1]) - 1];
      this.folded = false;
      if (step) this.at = this.steps.find(({ key }) => key === step.key)?.key ?? this.at;
      else if (KEYS.includes(/^(\w+):/.exec(why)?.[1] ?? "")) this.at = "";
    };
    // the core reads all of a new note before it writes any of it: a job is there as it was asked for, or not at all
    const note = this.note ?? { id: this.id, text: newNote(this.id, form.name), made: true };
    // a new job's empty folder is its owner's for as long as its form is open, also once its note is there
    if (note.made) this.runsIn(cx, form, (folder, cx) => this.save(cx, note, form, refused, folder), refused);
    else this.save(cx, note, form, refused);
    cx.notify();
  }

  /** Where a new job runs: the folder it was given, else its owner's. */
  runsIn(cx, /** @type {Record<string, any>} */ { folder, for_project: owner }, done, refused) {
    if (folder.trim() || !["atlas", "chats"].includes(owner)) return done(folder.trim() || (owner === "none" ? "~" : owner), cx);
    this.ask(
      cx,
      { type: "get_state" },
      ({ settings }, cx) => {
        const path = settings?.folders?.[owner]?.path;
        if (path) done(path, cx);
        else refused("Its owner has no folder yet. Say where it runs, under Settings.");
      },
      refused,
    );
  }

  /** Writes `form` into the note, with the folder it runs in; a note without a path is a new one. */
  save(cx, /** @type {{ id: string, text: string, path?: string, hash?: string, made?: boolean }} */ { id, path, text: base, hash, made }, form, refused, folder = form.folder) {
    const text = writeNote(base, { ...form, folder });
    const written = noteHash(text);
    const done = (path, cx) => {
      this.sending = false;
      if (same(this.values(), form)) {
        this.overlay.set_dirty(false);
        if (this.editing) this.stop();
        else this.overlay.commit(); // (its fields go when it has closed)
      } else {
        // it was changed meanwhile, or a field cleared: that stays, as a change of what was saved
        Object.assign(this, { note: { id, path, text: base, hash: written, made }, first: form });
        this.changed(cx);
      }
      this.saved(id, cx);
    };
    if (path && written === hash) return done(path, cx);
    this.ask(cx, { type: "job_save", text, ...(path && { path, based_on: hash }) }, (said, cx) => done(path ?? said.path, cx), refused);
  }

  /** Whether the note changed under what was typed: loading it again is the only way on then. */
  stale() {
    return !!this.note && this.refusal.includes(STALE);
  }

  ownerName() {
    const folder = this.owner.value();
    return this.projects.find(([value]) => value === folder)?.[1] || OWNERS.find(([value]) => value === folder)?.[1] || folder || "Not set";
  }

  /** When it runs, in a few words. */
  when() {
    const said = this.typed.schedule.value().trim();
    return TIMES.find(([value]) => value && value === said)?.[1] ?? (said || "Say when it runs");
  }

  /** A schedule of those that are offered, or "" to type one. */
  schedule(cx, value) {
    this.custom = !value;
    if (value) this.typed.schedule.set_value(value);
    else this.typed.schedule.focus();
    this.changed(cx);
  }

  /** The dialog of a new job. */
  render() {
    return dialog(this, (cx) => {
      this.turn++;
      this.note = null;
      this.sending = false;
      this.clear();
      this.tell();
      this.closed(cx);
      cx.notify();
    });
  }

  /** Edits share the job's detail pane with its run history. */
  inline(cancel, asNote, context) {
    return inline(this, cancel, asNote, context);
  }

  /** The note as it is now, in place of what was typed: the only way on when it changed. */
  reload(cx) {
    this.turn++;
    const typed = this.values();
    this.read(
      cx,
      this.note,
      (note, form) => {
        if (!same(this.values(), typed)) return; // what was typed since is not what was given up
        this.note = note;
        this.fill(form);
      },
      tell,
    );
  }
}

/** @returns {[string[], string[]]} */
const split = (list) => [list.map(([value]) => value), list.map(([, label]) => label)];
