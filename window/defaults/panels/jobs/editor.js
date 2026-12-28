// One ordered workflow, in the selected job and in New job. Only the selected row expands into fields.

import { Background, div } from "gpui-kit";
import { Badge, Button, Card, CodeEditor, Divider, Icon, IconButton, Input, Row, ScrollArea, Section, Select, SettingsGroup, Stack, Switch, Text, Tooltip } from "deckhand-ui";
import { store } from "deckhand";
import { frame, railNote } from "../modals/chrome.js";
import { browseButton } from "../modals/folder.js";
import { isOffline } from "../modals/parts.js";
import { canSend } from "./ask.js";
import { formErrors } from "./note.js";
import { STEPS_MAX, TITLES, addable, fills, movable } from "./steps.js";
import { firstLine } from "./words.js";

/** @typedef {import("./form.js").JobForm} JobForm */
/** @typedef {import("./form.js").Slot} Slot */
/** @typedef {import("./steps.js").Kind} Kind */

/** @typedef {import("./note.js").FormErrors} FormErrors */
/** @typedef {import("gpui-kit").Context | import("gpui-kit").AsyncContext} AnyContext */
/** @typedef {import("gpui-kit").Element} Element */

export const STEP_ICONS = /** @type {Record<Kind, string>} */ ({ script: "terminal", prompt: "message-square", "follow-up": "corner-down-right", handoff: "share-2" });
export const STEP_INK = /** @type {const} */ ({ script: "success", prompt: "accent", "follow-up": "info", handoff: "warning" });
const GUIDE = {
  prompt: "Tell pi what to do and what to include in the report.",
  script: "Write a shell command. Its output is available to later steps.",
  "follow-up": "Continue the previous prompt in the same session.",
  handoff: "Describe what each new session should do with its item.",
};
/** What each kind does, for who adds one. @type {[Kind, string][]} */
const DOES = [
  ["prompt", "Start a pi session"],
  ["script", "Run a shell command"],
  ["follow-up", "Continue the last prompt"],
  ["handoff", "Open a session per item"],
];
const [FIELD, SHORT] = [264, 120];

const press = (id, icon, label, act) => IconButton.new(id, icon, label).on_click((_, cx) => void act(cx));

/** What is wrong with a step that can be said already: that it is empty only once it was to be saved. @param {JobForm} form @param {FormErrors} errors @param {number} at */
const wrongs = (form, errors, at) => (errors.steps || []).filter((one) => one.at === at && (form.tried || (one.part === "name" ? form.steps[at]?.name.value() : form.steps[at]?.text.value().trim())));

// ---- the list ----

const entry = (/** @type {{ id: string, kind?: Kind, label: string, title?: string, about: string, no?: string, selected: boolean, wrong: boolean }} */ { id, kind, label, title = label, about, no = "", selected, wrong }, go) =>
  Row.new()
    .id(id)
    .spacing("sm")
    .inset("sm", "xs")
    .label(`${no && `Step ${no}: `}${label}${wrong ? ", not right yet" : ""}`)
    .selected(selected)
    .on_click((_, cx) => void go(cx))
    .children(no ? [Text.new(no).size("sm").ink("muted").mono()] : [])
    .child(Icon.new(kind ? STEP_ICONS[kind] : "sliders-horizontal").ink(kind ? STEP_INK[kind] : "secondary"))
    .child(Stack.new().flex_1().min_w_0().spacing("xxs").child(Tooltip.new(title).min_w_0().child(Text.new(title).weight(selected ? "semibold" : "medium"))).child(Text.new(about).size("xs").ink("muted").wrap()))
    .when(wrong, (row) => row.child(Icon.new("circle-alert").size("sm").ink("danger")));

/** The workflow and the job facts scroll independently. Keep the same split while editing. */
export const columns = (main, side, fields = null) => Row.new().size_full().min_h_0().align("stretch")
  .child(Stack.new().flex_1().min_w_0().min_h_0().child(main))
  .child(Divider.new().vertical())
  .child(Stack.new().w(side.width).flex_none().min_h_0().child(
    ScrollArea.new(`job-side-${side.id}-${fields ? "settings" : "summary"}`).child(
      Stack.new().inset("md").spacing("md").child(fields || side.summary).child(side.runs))));

/** Show enough of each step to review the job without entering edit mode. */
export function preview(id, i, kind, name, text, label, go, wrong = false) {
  const body = text.trimEnd();
  const lines = body.split("\n");
  const excerpt = lines.slice(0, kind === "script" ? 16 : 10).join("\n").slice(0, 1600);
  return Row.new().id(id).label(label).on_click((_, cx) => go(cx)).child(
    Card.new().flex_1().min_w_0().spacing("md")
      .child(Row.new().spacing("sm")
        .child(Badge.new(String(i + 1)).tone(STEP_INK[kind]))
        .child(Icon.new(STEP_ICONS[kind]).ink(STEP_INK[kind]))
        .child(Text.new(name ? `${TITLES[kind]} · ${name}` : TITLES[kind]).weight("semibold").flex_1().min_w_0().wrap())
        .when(wrong, (row) => row.child(Icon.new("circle-alert").ink("danger")))
        .child(Text.new(`${lines.length} ${lines.length === 1 ? "line" : "lines"}`).size("xs").ink("muted"))
        .child(Icon.new("pencil").size("sm").ink("secondary")))
      .child(Divider.new())
      .child(Text.new(excerpt || "Empty").mono(kind === "script").wrap())
      .when(excerpt.length < body.length, (el) => el.child(Text.new("Edit to see the full step…").size("sm").ink("accent"))));
}

function workflow(/** @type {JobForm} */ form, /** @type {FormErrors} */ errors, compact, side) {
  const { steps, removed } = form;
  const kinds = addable(steps);
  const wrong = form.tried && Object.keys(errors).some((key) => !["name", "steps"].includes(key));
  const at = form.chosen();
  const fields = at < 0 && !form.folded;
  const list = ScrollArea.new(fields ? "job-form-all" : "job-form-steps");
  const owner = form.ownerName();
  const configuration = entry({ id: "job-form-settings", label: "Settings", title: "Schedule & settings", about: form.when(), selected: fields, wrong }, (cx) => form.toggle(cx, ""))
    .when(!!owner, (row) => row.child(Tooltip.new(owner).min_w_0().child(Text.new(owner).size("sm").ink("secondary"))));
  const heading = configuration.child(Icon.new(fields ? "chevron-down" : "chevron-right").ink("muted"));
  if (side) list.child(Stack.new().inset("lg", "sm").child(Section.new("Steps").count(steps.length)));
  else {
    list.child(Stack.new().inset("sm", "xs").child(heading));
    if (fields) list.child(settings(form, errors));
  }
  for (const [i, { key, kind, name, text }] of steps.entries()) {
    const called = name.value().trim();
    const line = firstLine(text.value(), kind === "script");
    const selected = !form.folded && i === at;
    if (side && !selected) {
      const wrong = wrongs(form, errors, i).length > 0;
      const label = `Step ${i + 1}: ${called || line || TITLES[kind]}${wrong ? ", not right yet" : ""}`;
      list.child(Stack.new().flex_none().inset("lg", "sm").child(preview(`job-form-${key}`, i, kind, called, text.value(), label, (cx) => form.choose(cx, key), wrong)));
      continue;
    }
    const content = selected ? step(form, errors, i, side?.editorHeight ?? (compact ? 154 : 224)) : Stack.new().inset("sm", "xs").child(
      entry({
        id: `job-form-${key}`, kind, no: String(i + 1), label: called || line || TITLES[kind],
        title: called ? `${TITLES[kind]} · ${called}` : TITLES[kind], about: line || "Empty", selected, wrong: wrongs(form, errors, i).length > 0,
      }, (cx) => form.choose(cx, key)).child(Icon.new("chevron-right").ink("muted")),
    );
    list.child(Stack.new().flex_none().child(Divider.new()).child(content));
  }
  const add = Button.new("job-form-add").label("Add step").icon("plus").variant("ghost").selected(form.adding)
    .disabled(!kinds.length).tooltip(kinds.length ? "What runs after these" : `A job has at most ${STEPS_MAX} steps`)
    .on_click((_, cx) => ((form.adding = !form.adding), cx.notify()));
  list.child(Stack.new().inset("md", "sm").spacing("xs")
    .child(Row.new().flex_wrap().spacing("xs").child(add)
      .when(removed && steps.length < STEPS_MAX, (el) => el.child(Button.new("job-form-restore").label(`Undo remove ${TITLES[removed.step.kind]}`).size("sm").on_click((_, cx) => form.restore(cx)))))
    .when(form.adding, (el) => el.children(DOES.filter(([kind]) => kinds.includes(kind)).map(([kind, does]) =>
      entry({ id: `job-form-add-${kind}`, kind, label: TITLES[kind], about: does, selected: false, wrong: false }, (cx) => form.add(cx, kind)))))
    .when(form.tried && !steps.length, (el) => el.child(railNote("A job needs a Prompt or a Script."))));
  list.reveal(form.adding ? steps.length + (fields && !side ? 2 : 1) : form.folded ? -1 : at + 1);
  if (!side) return list;
  return columns(list, side, fields ? Stack.new().child(heading).child(settings(form, errors)) : null);
}

// ---- a step ----

function step(/** @type {JobForm} */ form, /** @type {FormErrors} */ errors, at, height) {
  const { kind, name, text } = form.steps[at];
  const wrong = wrongs(form, errors, at);
  const says = fills(form.steps.map((one) => ({ ...one, name: one.name.value(), text: "" })), at);
  const copies = kind !== "handoff" && form.steps.length < STEPS_MAX;
  return Stack.new()
    .flex_none()
    .child(
      Row.new()
        .flex_none()
        .spacing("sm")
        .inset("lg", "sm")
        .flex_wrap()
        .child(Row.new().spacing("xs")
          .label(`Step ${at + 1}: ${name.value().trim() || TITLES[kind]}${wrong.length ? ", not right yet" : ""}`)
          .on_click((_, cx) => form.toggle(cx, form.steps[at].key))
          .child(Icon.new("chevron-down").ink("muted"))
          .child(Icon.new(STEP_ICONS[kind]).ink(STEP_INK[kind])).child(Text.new(TITLES[kind]).weight("semibold"))
          .child(Text.new(`Step ${at + 1} of ${form.steps.length}`).size("sm").ink("muted")))
        .child(div().flex_1().flex_basis(132).min_w_0().child(Stack.new().max_w(440).child(Input.new(name).label("Step name").size("sm").invalid(wrong.some(({ part }) => part === "name")))))
        .child(Row.new().spacing("xs")
          .child(press("job-form-up", "arrow-up", "Move up (⌃⌥⇧↑)", (cx) => form.move(cx, at, -1)).disabled(!movable(form.steps, at, -1)))
          .child(press("job-form-down", "arrow-down", "Move down (⌃⌥⇧↓)", (cx) => form.move(cx, at, 1)).disabled(!movable(form.steps, at, 1)))
          .child(press("job-form-copy", "copy", "Duplicate step", (cx) => form.duplicate(cx, at)).disabled(!copies))
          .child(press("job-form-remove", "trash", "Remove step", (cx) => form.remove(cx, at)))),
    )
    .when(!wrong.length, (el) => el.child(Stack.new().flex_none().inset("lg", "xs").child(Text.new(GUIDE[kind]).size("sm").ink("secondary").wrap())))
    .when(wrong.length > 0, (el) => el.child(Stack.new().flex_none().inset("lg", "xs").children(wrong.map(({ why }) => Text.new(why).size("sm").ink("danger").wrap()))))
    .child(Stack.new().inset("lg", "xs").child(CodeEditor.new(text).label(`${TITLES[kind]}, step ${at + 1}`).height(height)))
    .when(says.length > 0, (el) => el.child(Row.new().flex_none().flex_wrap().inset("lg", "sm").spacing("md").children(says.map(([word, what]) => Text.new(`{${word}} ${what}`).size("sm").ink("muted").wrap()))));
}

// ---- the settings ----

function settings(/** @type {JobForm} */ form, /** @type {FormErrors} */ errors) {
  const { typed } = form;
  // Keep each field with its label, including when the control wraps below it in a narrow sheet.
  const row = (key, label, control, about = "", width = FIELD, error = errors[key]) => Row.new().id(`job-set-${key}`).inset("lg", "md").spacing("sm").flex_wrap()
    .child(Stack.new().flex_1().flex_basis(144).min_w_0().spacing("xxs")
      .child(Text.new(label).weight("medium").wrap())
      .when(about, (el) => el.child(Text.new(about).size("sm").ink("muted").wrap()))
      .when(form.tried && error && typeof error === "string", (el) => el.child(Text.new(String(error)).size("sm").ink("danger").wrap())))
    .child(Stack.new().w_full().max_w(width).min_w_0().child(control));
  const input = (key, label) => Input.new(typed[key]).label(label).invalid(form.tried && !!errors[key]).w_full();
  const field = (key, label, about = "", width = FIELD) => row(key, label, input(key, label), about, width);
  const select = (key, label, state, about = "", width = FIELD) => row(key, label, Select.new(state).label(label).on_change((_, cx) => form.changed(cx)).w_full(), about, width);
  const has = (...kinds) => form.steps.some(({ kind }) => kinds.includes(kind));
  const used = (...keys) => keys.some((key) => typed[key].value() || errors[key]);
  const groups = [
        SettingsGroup.new("When it runs")
          .child(row("time", "Schedule", Select.new(form.time).label("Schedule").on_change((value, cx) => form.schedule(cx, value)).w_full(), form.custom ? "Enter the schedule below." : "", FIELD, form.custom ? "" : errors.schedule))
          .when(form.custom, (el) => el.child(field("schedule", "Interval, date or cron", "Example: every 30m, at 2027-01-31 09:00 or 15 8 * * *")))
          .child(field("hours", "Active hours", "Optional · 07-22 means 7 am to 10 pm", SHORT))
          .when(form.note && !form.note.made, (el) =>
            el.child(row("enabled", "Enabled", Switch.new("job-form-enabled").checked(form.enabled === "true").on_change((on, cx) => ((form.enabled = String(on)), form.changed(cx))), "When off, only Run now can start this job.", SHORT)),
          ),
        SettingsGroup.new("Where it runs")
          .child(select("for_project", "Belongs to", form.owner, "Choose where to list this job."))
          .child(row("folder", "Runs in", Row.new().spacing("sm").flex_wrap()
            .child(div().flex_1().flex_basis(130).min_w_0().child(input("folder", "Runs in")))
            .child(browseButton("job-form-browse", (path) => typed.folder.set_value(path))), "", FIELD + 100))
          .child(field("touches", "Touches", "Paths it changes, separated by commas"))
          .when(used("worktree"), (el) => el.child(field("worktree", "Fresh worktree", "", SHORT))),
        SettingsGroup.new("Access and notifications")
          .child(select("access", "Access", form.access, "What pi may change", 160))
          .child(select("notify", "Notify", form.notify, "When to send a notification", 160))
          .child(field("model", "Model", "provider/model"))
          .when(has("handoff") || used("handoff_model"), (el) => el.child(field("handoff_model", "Handoff model", "provider/model, for the sessions it opens")))
          .when(has("script") || used("script_env"), (el) => el.child(field("script_env", "Script environment", "Names of variables it is given, separated by commas"))),
        SettingsGroup.new("Limits")
          .child(field("timeout", "Timeout", "20m, 2h", SHORT))
          .child(field("max_turns", "Max turns", "", SHORT))
          .child(field("max_cost", "Max cost", "US dollars per run, e.g. 0.50", SHORT))
          .when(has("script") || used("script_timeout"), (el) => el.child(field("script_timeout", "Script timeout", "5m", SHORT)))
          .when(has("handoff") || used("max_sessions"), (el) => el.child(field("max_sessions", "Handoff sessions", "How many it opens at most, 1 to 20", SHORT))),
  ];
  return Row.new().flex_none().inset("md", "sm").spacing("md").flex_wrap().align("start")
    .children(groups.map((group) => Stack.new().flex_1().flex_basis(340).min_w_0().child(group)));
}

// ---- all of it ----

/** `title`: what the page around it does not say. */
function editor(/** @type {JobForm} */ form, /** @type {{ title?: string, save: string, cancel: (cx: AnyContext) => void, more?: Element[], compact?: boolean, context?: Element, history?: Element, side?: ReturnType<import("./main.js").default["side"]> }} */ { title = "", save, cancel, more = [], compact = false, context, history, side }) {
  const s = store.getState();
  const offline = isOffline(s);
  const canSave = canSend("job.save", s);
  const canReload = canSend("job.list", s);
  const { primary, surface } = form.cx.theme().colors;
  const errors = formErrors(form.values());
  const nameless = form.tried && errors.name;
  const keys = div().size_full().track_focus(form.keys);
  // Escape in the dialog is the dialog's own
  keys.on_key_down((event, cx) => {
    if (event.keystroke === "escape" && !title) return cx.stop_propagation(), cancel(cx);
    form.key(event, cx);
  });
  return keys.child(
    Stack.new()
      .size_full()
      .child(
        Row.new()
          .flex_none()
          .spacing("sm")
          .inset("lg", "sm")
          .bg(Background.linear_gradient(105, primary, surface).opacity(0.1))
          .flex_wrap()
          .children(title ? [Icon.new("calendar").ink("warning"), Text.new(title).size("lg").weight("semibold").flex_none()] : [])
          .child(div().flex_1().flex_basis(152).min_w_0().child(Stack.new().max_w(640).child(Input.new(form.name).label("Name").invalid(!!nameless))))
          .children([form.stale() ? Button.new("job-form-reload").label("Load the note again").disabled(form.sending || !canReload).on_click((_, cx) => form.reload(cx)) : null, ...more].filter(Boolean))
          .child(Row.new().spacing("sm")
            .child(Button.new("job-form-cancel").label("Cancel").on_click((_, cx) => void cancel(cx)))
            .child(Button.new("job-form-save").label(save).tooltip("⌘↩").variant("primary").loading(form.sending).disabled(!canSave).on_click((_, cx) => form.submit(cx)))),
      )
      .when(offline, (el) => el.child(Row.new().flex_none().inset("lg", "xs").child(Text.new("Not connected: your draft stays here.").size("sm").ink("warning").wrap())))
      .when(form.refusal || nameless, (el) => el.child(Row.new().flex_none().inset("lg", "xs").child(Text.new(form.refusal || errors.name).size("sm").ink("danger").wrap())))
      .child(Divider.new())
      .when(context, (el) => el.child(context))
      .child(history || workflow(form, errors, compact, side)),
  );
}

/** The dialog of a new job. @param {(cx: AnyContext) => void} closed */
export const dialog = (/** @type {JobForm} */ form, closed) => {
  const name = form.note ? "Edit job" : "New job";
  return frame(form.overlay, name, "feed").height(560)
    .on_submit((cx) => form.submit(cx))
    .on_close((_, cx) => void closed(cx))
    .child(editor(form, { title: name, save: form.note ? "Save" : "Create job", cancel: () => form.overlay.close() }));
};

/** The selected job's own pane, not a separate page. */
export const inline = (/** @type {JobForm} */ form, /** @type {(cx: AnyContext) => void} */ cancel, /** @type {(cx: AnyContext) => void} */ asNote, context) =>
  editor(form, { save: "Save", cancel, ...context, more: [press("job-form-note", "file-text", "Edit as note", asNote).disabled(!canSend("job.open"))] });
