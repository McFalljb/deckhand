// The form that writes a job: a new one, or the note of one there is.

import { Button, FormModal, Input, InputState, OverlayState, Row, Select, SelectState, Stack, Switch, Text, TextArea, TextAreaState } from "deckhand-ui";
import { toast } from "deckhand";
import { ask } from "./ask.js";
import { BLANK, MORE, formErrors, noteHash, readNote, writeNote } from "./note.js";

const TIMES = [["manual", "Only when I run it"], ["0 * * * *", "Every hour"], ["every 2h", "Every 2 hours"], ["0 7 * * *", "Every day at 07:00"], ["0 7 * * 1-5", "Weekdays at 07:00"], ["", "Another schedule"]];
const OWNERS = [["none", "Standalone"], ["atlas", "Atlas"], ["chats", "Chats"]];
const STALE = "the note changed on disk";

/** A field and what helps, or what is wrong, under it. */
const field = (label, control, hint = "", error = "") =>
  Stack.new()
    .spacing("xs")
    .flex_1()
    .min_w_0()
    .child(Text.new(label).weight("medium"))
    .child(control)
    .when(error || hint, (el) => el.child(Text.new(error || hint).size("sm").ink(error ? "danger" : "muted").wrap()));

const pair = (...fields) => Row.new().align("start").spacing("lg").children(fields);
const options = (state, list) => state.set_options(list.map(([value, label]) => ({ value, label })));

export class JobForm {
  /** @param {(id: string, cx: import("gpui-kit").Context) => void} saved */
  constructor(saved) {
    this.saved = saved;
    this.overlay = OverlayState.new("modal");
    this.note = null; // {id, path, text, hash} of the job that is edited, and `made`: what the core wrote into a new one
    this.projects = [];
    this.first = /** @type {Record<string, any>} */ ({ ...BLANK });
    this.enabled = "true";
    this.plain = true;
    this.more = false;
    this.tried = false;
    this.sending = false;
    this.refusal = "";

    this.name = InputState.new("Name the job");
    this.prompt = TextAreaState.new("What should pi do, and what should it report?");
    this.schedule = InputState.new("every 30m, 0 7 * * 1-5 or manual");
    this.time = SelectState.new(...split(TIMES), "manual");
    this.owner = SelectState.new(...split(OWNERS), "none");
    this.harness = SelectState.new(["pi"], ["pi"], "pi");
    this.access = SelectState.new(["read", "full"], ["Read only", "Full"], "read");
    this.notify = SelectState.new(["always", "attention", "never"], ["Always", "Needs attention", "Never"], "always");
    this.folder = InputState.new("Its owner’s folder");
    this.model = InputState.new("pi default");
    this.max_turns = InputState.new("Default");
    this.timeout = InputState.new("Default");
    this.extra = Object.fromEntries(MORE.map(([key, , placeholder]) => [key, InputState.new(placeholder)]));

    for (const state of [this.name, this.prompt, this.folder, this.model, this.max_turns, this.timeout, ...Object.values(this.extra)]) state.on("change", (_, cx) => this.changed(cx));
    this.schedule.on("change", (_, cx) => {
      this.time.set_value(TIMES.some(([value]) => value === this.schedule.value()) ? this.schedule.value() : "");
      this.changed(cx);
    });
  }

  /** @returns {Record<string, any>} */
  values() {
    const texts = Object.fromEntries(Object.entries({ name: this.name, prompt: this.prompt, schedule: this.schedule, folder: this.folder, model: this.model, max_turns: this.max_turns, timeout: this.timeout, ...this.extra }).map(([key, state]) => [key, state.value()]));
    return { ...texts, plain: this.plain, enabled: this.enabled, for_project: this.owner.value() ?? "", access: this.access.value(), notify: this.notify.value() };
  }

  dirty() {
    const now = this.values();
    return Object.keys(now).some((key) => now[key] !== this.first[key]);
  }

  changed(cx) {
    this.overlay.set_dirty(this.dirty());
    cx.notify();
  }

  /** Puts `form` in the fields: what it holds is then nothing to lose. */
  fill(form) {
    Object.assign(this, { first: form, enabled: form.enabled, plain: form.plain, more: MORE.some(([key]) => form[key]), tried: false, sending: false, refusal: "" });
    const owners = [...OWNERS, ...this.projects];
    // a note can name its owner another way, or one that is gone
    if (!owners.some(([value]) => value === form.for_project)) owners.unshift([form.for_project, form.for_project || "Not set"]);
    options(this.owner, owners);
    for (const [key, state] of Object.entries({ name: this.name, prompt: this.prompt, schedule: this.schedule, folder: this.folder, model: this.model, max_turns: this.max_turns, timeout: this.timeout, access: this.access, notify: this.notify, owner: this.owner, ...this.extra }))
      state.set_value(form[key === "owner" ? "for_project" : key]);
    this.overlay.set_dirty(false);
  }

  /** `projects`: each one's folder, name and id. */
  create(projects, folder = "") {
    if (this.overlay.is_open()) return;
    this.note = null;
    this.projects = projects;
    this.fill({ ...BLANK, for_project: projects.some(([value]) => value === folder) ? folder : "none" });
    this.overlay.open();
  }

  /** Opens the note of a job as it is on disk now, never what the list shows of it. */
  edit(cx, job, projects) {
    if (this.sending) return;
    this.read(cx, job.id, (note, form, cx) => {
      const own = projects.find(([, , id]) => id === job.owner_project);
      this.note = note;
      this.projects = projects.map((one) => (one === own && form.for_project ? [form.for_project, own[1]] : one));
      this.fill(form);
      if (!this.overlay.is_open()) this.overlay.open();
    });
  }

  /** `done` hears the note of a job, by its id or its path. */
  read(cx, which, done, refused) {
    ask(
      cx,
      { type: "job_list" },
      ({ jobs = [] }, cx) => {
        const found = jobs.find((one) => one.id === which || one.path === which);
        if (!found?.path) return (refused ?? toast)("The job’s note is not there any more.", "danger");
        ask(
          cx,
          { type: "doc_open", path: found.path },
          (doc, cx) => {
            const { form, error } = readNote(doc.text);
            const why = doc.dirty ? "The note has unsaved changes in an editor tab. Save or close it first." : error;
            if (why) return (refused ?? toast)(why, "danger");
            done({ id: found.id, path: found.path, text: doc.text, hash: noteHash(doc.text) }, form, cx);
          },
          refused,
        );
      },
      refused,
    );
  }

  submit(cx) {
    if (this.sending) return;
    const form = this.values();
    this.tried = true;
    this.refusal = "";
    if (Object.keys(formErrors(form)).length > 0) return cx.notify();
    this.sending = true;
    const refused = (why) => {
      this.sending = false;
      this.refusal = why;
    };
    if (this.note) this.save(cx, this.note, form, refused);
    else {
      // the core writes the note, with its owner's folder; the settings it takes no argument for are an edit of it
      const base = { name: form.name.trim(), schedule: form.schedule.trim(), prompt: form.prompt.trim(), for_project: form.for_project };
      const request = form.folder.trim() ? { ...base, folder: form.folder.trim() } : base;
      ask(
        cx,
        { type: "job_create", ...request },
        ({ path }, cx) => {
          this.read(
            cx,
            path,
            (note, made, cx) => {
              // from here a second try edits this job, and makes no other one
              this.note = { ...note, made: { ...made, asked: form.for_project } };
              this.save(cx, this.note, form, refused);
            },
            refused,
          );
        },
        refused,
      );
    }
    cx.notify();
  }

  save(cx, note, values, refused) {
    const { made } = note;
    // a new job has the folder and the owner as the core wrote them, until the user says another
    const kept = made && { folder: values.folder.trim() || made.folder, for_project: values.for_project === made.asked ? made.for_project : values.for_project };
    const text = writeNote(note.text, { ...values, ...kept });
    const done = (cx) => {
      this.sending = false;
      this.overlay.set_dirty(false);
      this.overlay.commit();
      this.saved(note.id, cx);
    };
    if (text === note.text) return done(cx);
    ask(cx, { type: "job_save", path: note.path, text, based_on: note.hash }, (_, cx) => done(cx), refused);
  }

  render() {
    const errors = formErrors(this.values());
    const wrong = Object.keys(errors).length > 0;
    const say = (key) => (this.tried ? errors[key] : "") ?? "";
    const input = (state, key, label) => Input.new(state).label(label).invalid(!!say(key));
    const stale = this.note && this.refusal.includes(STALE);
    return FormModal.new(this.overlay, this.note ? "Edit job" : "New job")
      .description("A job runs pi on a prompt, on a schedule or when you run it.")
      .width(680)
      .submit_label(this.note ? "Save job" : "Create job")
      .submitting(this.sending)
      .submit_disabled(this.tried && wrong)
      .on_submit((cx) => this.submit(cx))
      .on_close((_, cx) => {
        this.note = null;
        this.sending = false;
        cx.notify();
      })
      .when(stale, (el) => el.footer_action(Button.new("job-form-reload").label("Load the note again").on_click((_, cx) => this.reload(cx))))
      .when(this.refusal, (el) => el.child(Text.new(this.refusal).ink("danger").wrap()))
      .child(field("Name", input(this.name, "name", "Name"), "", say("name")))
      .child(
        pair(
          field("Belongs to", Select.new(this.owner).label("Belongs to").on_change((_, cx) => this.changed(cx)), "Where it is listed, and where it runs."),
          field("Harness", Select.new(this.harness).label("Harness").disabled(true), "Jobs run pi."),
        ),
      )
      .child(
        pair(
          field("Schedule", Select.new(this.time).label("Schedule").on_change((value, cx) => (value ? this.schedule.set_value(value) : this.schedule.focus(), this.changed(cx)))),
          field("Interval, date or cron", input(this.schedule, "schedule", "Interval, date or cron"), "every 30m · at 2027-01-31 09:00 · 15 8 * * *", say("schedule")),
        ),
      )
      .child(field(this.plain ? "Prompt" : "Steps", TextArea.new(this.prompt).label(this.plain ? "Prompt" : "Steps").height(160), this.plain ? "" : "Each step starts with its heading: ## Script, ## Prompt, ## Follow-up or ## Handoff.", say("prompt")))
      .child(pair(field("Max turns", input(this.max_turns, "max_turns", "Max turns"), "", say("max_turns")), field("Timeout", input(this.timeout, "timeout", "Timeout"), "20m, 2h", say("timeout"))))
      .child(
        pair(
          field("Access", Select.new(this.access).label("Access").on_change((_, cx) => this.changed(cx)), "What pi may change."),
          field("Notify", Select.new(this.notify).label("Notify").on_change((_, cx) => this.changed(cx)), "When a run tells you."),
        ),
      )
      .child(
        Row.new()
          .justify("between")
          .child(Switch.new("job-form-enabled").label("Enabled").checked(this.enabled === "true").disabled(!this.note).on_change((on, cx) => ((this.enabled = String(on)), this.changed(cx))))
          .child(Button.new("job-form-more").label(this.more ? "Fewer settings" : "More settings").variant("ghost").on_click((_, cx) => ((this.more = !this.more), cx.notify()))),
      )
      .when(this.more || Object.keys(errors).some((key) => ["folder", "max_cost"].includes(key)), (el) =>
        el
          .child(pair(field("Runs in", input(this.folder, "folder", "Runs in"), "", say("folder")), field("Model", Input.new(this.model).label("Model"), "provider/model")))
          .children(rows(MORE).map((two) => pair(...two.map(([key, label]) => field(label, input(this.extra[key], key, label), "", say(key)))))),
      );
  }

  /** The note as it is now, in place of what was typed: the only way on when it changed. */
  reload(cx) {
    this.read(cx, this.note.id, (note, form) => {
      this.note = note;
      this.fill(form);
    });
  }
}

/** @returns {[string[], string[]]} */
const split = (list) => [list.map(([value]) => value), list.map(([, label]) => label)];
const rows = (list) => list.flatMap((_, i) => (i % 2 === 0 ? [list.slice(i, i + 2)] : []));
