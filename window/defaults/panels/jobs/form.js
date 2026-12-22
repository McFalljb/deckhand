// The form that writes a job: a new one in a dialog, or the note of one there is, in the place of its details.

import { Button, CodeEditor, CodeEditorState, Divider, FormModal, Input, InputState, OverlayState, Row, ScrollArea, Select, SelectState, Stack, Switch, Text } from "deckhand-ui";
import { toast } from "deckhand";
import { browseButton } from "../modals/folder.js";
import { ask } from "./ask.js";
import { BLANK, MORE, formErrors, newId, newNote, noteHash, readNote, writeNote } from "./note.js";

const TIMES = [["manual", "Only when I run it"], ["0 * * * *", "Every hour"], ["every 2h", "Every 2 hours"], ["0 7 * * *", "Every day at 07:00"], ["0 7 * * 1-5", "Weekdays at 07:00"], ["", "Another schedule"]];
const OWNERS = [["none", "Standalone"], ["atlas", "Atlas"], ["chats", "Chats"]];
const STALE = "the note changed on disk";
/** The fields that are only there under "More settings". */
const HIDDEN = ["folder", "model", ...MORE.map(([key]) => key)];

const tell = (why) => toast(why, "danger");
/** Whether two forms say the same. */
const same = (a, b) => Object.keys(a).every((key) => a[key] === b[key]);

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
  /**
   * @param {(id: string, cx: import("gpui-kit").Context) => void} saved
   * @param {(cx: import("gpui-kit").Context) => void} closed  the dialog of a new job
   * @param {() => void} stopped  the edit in place
   */
  constructor(saved, closed, stopped) {
    this.saved = saved;
    this.closed = closed;
    this.stopped = stopped;
    this.turn = 0; // of what was begun last: an answer to anything before it is of a draft that is gone
    this.overlay = OverlayState.new("modal"); // of a new job
    this.editing = ""; // the job whose note is edited in place, as the list keys it
    this.note = null; // {id, path, text, hash} of the job that is edited, `made` when this form made it
    this.id = ""; // what a new job will have, the same at every try: the core writes no second note with it
    this.projects = [];
    this.first = /** @type {Record<string, any>} */ ({ ...BLANK });
    this.enabled = "true";
    this.plain = true;
    this.more = false;
    this.tried = false;
    this.sending = false;
    this.refusal = "";

    this.name = InputState.new("Name the job");
    this.prompt = CodeEditorState.new("markdown", "What should pi do, and what should it report?");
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
    return !same(this.values(), this.first);
  }

  /** Whether to end the edit in place loses something: a change, or what becomes of a save on its way. */
  unsaved() {
    return this.editing !== "" && (this.sending || this.dirty());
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
    this.stopped();
  }

  /** `projects`: each one's folder, name and id. */
  create(projects, folder = "") {
    if (this.is_open()) return;
    this.turn++;
    Object.assign(this, { note: null, id: newId(), projects });
    this.fill({ ...BLANK, for_project: projects.some(([value]) => value === folder) ? folder : "none" });
    this.overlay.open();
  }

  /** Opens the note of a job of this Mac as it is on disk now, never what the list shows of it. */
  edit(cx, job, projects) {
    if (this.sending || this.is_open()) return;
    this.turn++;
    this.ask(cx, { type: "job_list" }, ({ jobs = [] }, cx) => {
      const found = jobs.find((one) => one.id === job.id);
      if (!found?.path) return tell("The job’s note is not there any more.");
      this.read(
        cx,
        { id: job.id, path: found.path },
        (note, form) => {
          const own = projects.find(([, , id]) => id === job.owner_project);
          this.note = note;
          this.projects = projects.map((one) => (one === own && form.for_project ? [form.for_project, own[1]] : one));
          this.fill(form);
          this.editing = `0:${job.id}`;
          this.name.focus(); // the button that was pressed is gone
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
          open(cx, ({ text }) => {
            const { form, error } = readNote(text);
            if (error) return refused(error);
            done({ id, path, text, hash: noteHash(text) }, form);
          }),
        refused,
      ),
    );
  }

  submit(cx) {
    if (this.sending) return;
    const form = this.values();
    this.tried = true;
    this.refusal = "";
    if (Object.keys(formErrors(form)).length > 0) return cx.notify();
    this.turn++;
    this.sending = true;
    const refused = (why) => {
      this.sending = false;
      this.refusal = why;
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
        else refused("Its owner has no folder yet. Say where it runs, under More settings.");
      },
      refused,
    );
  }

  /** Writes `form` into the note, with the folder it runs in; a note without a path is a new one. */
  save(cx, /** @type {{ id: string, text: string, path?: string, hash?: string, made?: boolean }} */ { id, path, text: before, hash, made }, form, refused, folder = form.folder) {
    const text = writeNote(before, { ...form, folder });
    const done = (path, cx) => {
      this.sending = false;
      if (same(this.values(), form)) {
        this.overlay.set_dirty(false);
        if (this.editing) this.stop();
        else this.overlay.commit();
      } else {
        // it was changed meanwhile, or a field cleared: that stays, as a change of what was saved
        Object.assign(this, { note: { id, path, text, hash: noteHash(text), made }, first: form });
        this.changed(cx);
      }
      this.saved(id, cx);
    };
    if (path && text === before) return done(path, cx);
    this.ask(cx, { type: "job_save", text, ...(path && { path, based_on: hash }) }, (said, cx) => done(path ?? said.path, cx), refused);
  }

  /** Whether it cannot be sent as it is, which it says once that was tried. */
  blocked() {
    return this.tried && Object.keys(formErrors(this.values())).length > 0;
  }

  /** What the core refused, and the way on when the note changed on disk. */
  again() {
    return this.note && this.refusal.includes(STALE) ? Button.new("job-form-reload").label("Load the note again").on_click((_, cx) => this.reload(cx)) : null;
  }

  /** The dialog of a new job. */
  render() {
    const again = this.again();
    const form = FormModal.new(this.overlay, this.note ? "Edit job" : "New job")
      .description("A job runs pi on a prompt, on a schedule or when you run it.")
      .width(760)
      .submit_label(this.note ? "Save job" : "Create job")
      .submitting(this.sending)
      .submit_disabled(this.blocked())
      .on_submit((cx) => this.submit(cx))
      .on_close((_, cx) => {
        this.turn++;
        this.note = null;
        this.sending = false;
        this.closed(cx);
        cx.notify();
      });
    return this.fields(again ? form.footer_action(again) : form, 260);
  }

  /**
   * The job that is edited, in the place of its details.
   * @param {string} title
   * @param {(cx: import("gpui-kit").Context) => void} cancel
   * @param {(cx: import("gpui-kit").Context) => void} asNote
   */
  inline(title, cancel, asNote) {
    const again = this.again();
    const press = (id, label, act) => Button.new(id).label(label).on_click((_, cx) => act(cx));
    return Stack.new()
      .size_full()
      .spacing("none")
      .child(
        Row.new()
          .align("center")
          .justify("between")
          .spacing("md")
          .inset("lg", "md")
          .child(Stack.new().spacing("xxs").flex_1().min_w_0().child(Text.new("Edit job").size("sm").ink("muted")).child(Text.new(title).size("lg").weight("semibold")))
          .child(
            Row.new()
              .spacing("xs")
              .children([...(again ? [again] : []), press("job-form-note", "Edit as note", asNote).icon("file-text").variant("ghost"), press("job-form-cancel", "Cancel", cancel)])
              .child(press("job-form-save", "Save job", (cx) => this.submit(cx)).variant("primary").loading(this.sending).disabled(this.blocked())),
          ),
      )
      .child(Divider.new())
      .child(ScrollArea.new("job-form").child(this.fields(Stack.new().spacing("lg").inset("lg"), 360)));
  }

  /** Puts the fields in `into`: a dialog, or a column. */
  fields(into, promptHeight) {
    const errors = formErrors(this.values());
    const say = (key) => (this.tried ? errors[key] : "") ?? "";
    const input = (state, key, label) => Input.new(state).label(label).invalid(!!say(key));
    const prompt = this.plain ? "Prompt" : "Steps";
    return into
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
      .child(field(prompt, CodeEditor.new(this.prompt).label(prompt).height(promptHeight), this.plain ? "" : "Each step starts with its heading: ## Script, ## Prompt, ## Follow-up or ## Handoff.", say("prompt")))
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
      .when(this.more || Object.keys(errors).some((key) => HIDDEN.includes(key)), (el) =>
        el
          .child(pair(field("Runs in", Row.new().spacing("sm").child(input(this.folder, "folder", "Runs in").flex_1().min_w_0()).child(browseButton("job-form-browse", (path) => this.folder.set_value(path))), "", say("folder")), field("Model", input(this.model, "model", "Model"), "provider/model", say("model"))))
          .children(rows(MORE).map((two) => pair(...two.map(([key, label]) => field(label, input(this.extra[key], key, label), "", say(key)))))),
      );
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
const rows = (list) => list.flatMap((_, i) => (i % 2 === 0 ? [list.slice(i, i + 2)] : []));
