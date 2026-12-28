// How the form of a job looks, in the dialog of a new one and in the page of one there is: its steps on the
// left, from the first that runs to the last, with the settings over them, and what is chosen there beside it.

import { Background, div } from "gpui-kit";
import { Button, CodeEditor, Divider, Icon, IconButton, Input, Row, ScrollArea, Select, SettingsGroup, Stack, Switch, Text, Tooltip } from "deckhand-ui";
import { frame, railNote, railTitle } from "../modals/chrome.js";
import { browseButton } from "../modals/folder.js";
import { formErrors } from "./note.js";
import { STEPS_MAX, TITLES, addable, fills, movable } from "./steps.js";
import { firstLine } from "./words.js";

/** @typedef {import("./form.js").JobForm} JobForm */
/** @typedef {import("./form.js").Slot} Slot */
/** @typedef {import("./steps.js").Kind} Kind */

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
const [RAIL, FIELD, SHORT] = [208, 264, 120];

const press = (id, icon, label, act) => IconButton.new(id, icon, label).on_click((_, cx) => void act(cx));

/** What is wrong with a step that can be said already: that it is empty only once it was to be saved. */
const wrongs = (form, errors, at) => (errors.steps || []).filter((one) => one.at === at && (form.tried || (one.part === "name" ? form.steps[at]?.name.value() : form.steps[at]?.text.value().trim())));

// ---- the list ----

const entry = (/** @type {{ id: string, kind?: Kind, label: string, about: string, no?: string, selected: boolean, wrong: boolean }} */ { id, kind, label, about, no = "", selected, wrong }, go) =>
  Row.new()
    .id(id)
    .spacing("sm")
    .inset("sm", "xs")
    .label(`${no && `Step ${no}: `}${label}${wrong ? ", not right yet" : ""}`)
    .selected(selected)
    .on_click((_, cx) => void go(cx))
    .children(no ? [Text.new(no).size("sm").ink("muted").mono()] : [])
    .child(Icon.new(kind ? STEP_ICONS[kind] : "sliders-horizontal").ink(kind ? STEP_INK[kind] : "secondary"))
    .child(Stack.new().flex_1().min_w_0().spacing("xxs").child(Tooltip.new(label).min_w_0().child(Text.new(label).weight(selected ? "semibold" : "medium"))).child(Text.new(about).size("xs").ink("muted").wrap()))
    .when(wrong, (row) => row.child(Icon.new("circle-alert").size("sm").ink("danger")));

function rail(/** @type {JobForm} */ form, errors, compact) {
  const kinds = addable(form.steps);
  const settings = Object.keys(errors).some((key) => !["name", "steps"].includes(key));
  const { removed } = form;
  return Stack.new()
    .when(compact, (el) => el.w_full())
    .when(!compact, (el) => el.w(RAIL))
    .flex_none()
    .h_full()
    .child(
      ScrollArea.new("job-form-steps").child(
        Stack.new()
          .spacing("xxs")
          .inset("sm")
          .child(entry({ id: "job-form-settings", label: "Settings", about: form.when(), selected: !form.at, wrong: form.tried && settings }, (cx) => form.choose(cx, "")))
          .child(Divider.new())
          .child(railTitle("Steps"))
          .children(
            form.steps.map(({ key, kind, name, text }, i) => {
              const [called, line] = [name.value().trim(), firstLine(text.value(), kind === "script")];
              return entry(
                { id: `job-form-${key}`, kind, no: String(i + 1), label: called || line || TITLES[kind], about: called || line ? TITLES[kind] : "Empty", selected: form.at === key, wrong: wrongs(form, errors, i).length > 0 },
                (cx) => form.choose(cx, key),
              );
            }),
          )
          .child(
            Row.new()
              .inset("none", "xs")
              .child(
                Button.new("job-form-add")
                  .label("Add step")
                  .icon("plus")
                  .variant("ghost")
                  .selected(form.adding)
                  .disabled(kinds.length === 0)
                  .tooltip(kinds.length > 0 ? "What runs after these" : `A job has at most ${STEPS_MAX} steps`)
                  .on_click((_, cx) => ((form.adding = !form.adding), cx.notify())),
              ),
          )
          .when(form.adding, (el) =>
            el.children(DOES.filter(([kind]) => kinds.includes(kind)).map(([kind, does]) => entry({ id: `job-form-add-${kind}`, kind, label: TITLES[kind], about: does, selected: false, wrong: false }, (cx) => form.add(cx, kind)))),
          )
          .when(form.tried && form.steps.length === 0, (el) => el.child(railNote("A job needs a Prompt or a Script.")))
          .when(removed && form.steps.length < STEPS_MAX, (el) =>
            el.child(
              Row.new()
                .inset("sm", "xs")
                .spacing("xs")
                .child(Text.new(`${TITLES[removed?.step.kind ?? "prompt"]} removed`).size("sm").ink("muted").flex_1().min_w_0())
                .child(Button.new("job-form-restore").label("Undo").size("sm").variant("ghost").on_click((_, cx) => form.restore(cx))),
            ),
          ),
      ),
    );
}

// ---- a step ----

function step(/** @type {JobForm} */ form, errors, at) {
  const { kind, name, text } = form.steps[at];
  const wrong = wrongs(form, errors, at);
  const says = fills(form.steps.map((one) => ({ ...one, name: one.name.value(), text: "" })), at);
  const copies = kind !== "handoff" && form.steps.length < STEPS_MAX;
  return Stack.new()
    .size_full()
    .child(
      Row.new()
        .flex_none()
        .spacing("sm")
        .inset("lg", "sm")
        .flex_wrap()
        .child(Row.new().spacing("sm").child(Icon.new(STEP_ICONS[kind]).ink(STEP_INK[kind])).child(Text.new(TITLES[kind]).weight("semibold"))
          .child(Text.new(`Step ${at + 1} of ${form.steps.length}`).size("sm").ink("muted")))
        .child(div().flex_1().flex_basis(132).min_w_0().child(Input.new(name).label("Step name").size("sm").invalid(wrong.some(({ part }) => part === "name"))))
        .child(Row.new().spacing("xs")
          .child(press("job-form-up", "arrow-up", "Move up (⌃⌥⇧↑)", (cx) => form.move(cx, at, -1)).disabled(!movable(form.steps, at, -1)))
          .child(press("job-form-down", "arrow-down", "Move down (⌃⌥⇧↓)", (cx) => form.move(cx, at, 1)).disabled(!movable(form.steps, at, 1)))
          .child(press("job-form-copy", "copy", "Duplicate step", (cx) => form.duplicate(cx, at)).disabled(!copies))
          .child(press("job-form-remove", "trash", "Remove step", (cx) => form.remove(cx, at)))),
    )
    .when(!wrong.length, (el) => el.child(Stack.new().flex_none().inset("lg", "xs").child(Text.new(GUIDE[kind]).size("sm").ink("secondary").wrap())))
    .when(wrong.length > 0, (el) => el.child(Stack.new().flex_none().inset("lg", "xs").children(wrong.map(({ why }) => Text.new(why).size("sm").ink("danger").wrap()))))
    .child(Stack.new().flex_1().min_h_0().inset("lg", "xs").child(CodeEditor.new(text).label(`${TITLES[kind]}, step ${at + 1}`).fill()))
    .when(says.length > 0, (el) => el.child(Row.new().flex_none().flex_wrap().inset("lg", "sm").spacing("md").children(says.map(([word, what]) => Text.new(`{${word}} ${what}`).size("sm").ink("muted").wrap()))));
}

// ---- the settings ----

function settings(/** @type {JobForm} */ form, errors) {
  const { typed } = form;
  // Keep each field with its label, including when the control wraps below it in a narrow sheet.
  const row = (key, label, control, about = "", width = FIELD, error = errors[key]) => Row.new().id(`job-set-${key}`).inset("lg", "md").spacing("sm").flex_wrap()
    .child(Stack.new().flex_1().flex_basis(144).min_w_0().spacing("xxs")
      .child(Text.new(label).weight("medium").wrap())
      .when(about, (el) => el.child(Text.new(about).size("sm").ink("muted").wrap()))
      .when(form.tried && error, (el) => el.child(Text.new(error).size("sm").ink("danger").wrap())))
    .child(Stack.new().w_full().max_w(width).min_w_0().child(control));
  const input = (key, label) => Input.new(typed[key]).label(label).invalid(form.tried && !!errors[key]).w_full();
  const field = (key, label, about = "", width = FIELD) => row(key, label, input(key, label), about, width);
  const select = (key, label, state, about = "", width = FIELD) => row(key, label, Select.new(state).label(label).on_change((_, cx) => form.changed(cx)).w_full(), about, width);
  const has = (...kinds) => form.steps.some(({ kind }) => kinds.includes(kind));
  const used = (...keys) => keys.some((key) => typed[key].value() || errors[key]);
  return ScrollArea.new("job-form-all").child(
    Stack.new()
      .spacing("lg")
      .inset("lg")
      .child(
        SettingsGroup.new("When it runs")
          .child(row("time", "Schedule", Select.new(form.time).label("Schedule").on_change((value, cx) => form.schedule(cx, value)).w_full(), form.custom ? "Enter the schedule below." : "", FIELD, form.custom ? "" : errors.schedule))
          .when(form.custom, (el) => el.child(field("schedule", "Interval, date or cron", "Example: every 30m, at 2027-01-31 09:00 or 15 8 * * *")))
          .child(field("hours", "Active hours", "Optional · 07-22 means 7 am to 10 pm", SHORT))
          .when(form.note && !form.note.made, (el) =>
            el.child(row("enabled", "Enabled", Switch.new("job-form-enabled").checked(form.enabled === "true").on_change((on, cx) => ((form.enabled = String(on)), form.changed(cx))), "When off, only Run now can start this job.", SHORT)),
          ),
      )
      .child(
        SettingsGroup.new("Where it runs")
          .child(select("for_project", "Belongs to", form.owner, "Choose where to list this job."))
          .child(row("folder", "Runs in", Row.new().spacing("sm").flex_wrap()
            .child(div().flex_1().flex_basis(130).min_w_0().child(input("folder", "Runs in")))
            .child(browseButton("job-form-browse", (path) => typed.folder.set_value(path))), "", FIELD + 100))
          .child(field("touches", "Touches", "Paths it changes, separated by commas"))
          .when(used("worktree"), (el) => el.child(field("worktree", "Fresh worktree", "", SHORT))),
      )
      .child(
        SettingsGroup.new("Access and notifications")
          .child(select("access", "Access", form.access, "What pi may change", 160))
          .child(select("notify", "Notify", form.notify, "When to send a notification", 160))
          .child(field("model", "Model", "provider/model"))
          .when(has("handoff") || used("handoff_model"), (el) => el.child(field("handoff_model", "Handoff model", "provider/model, for the sessions it opens")))
          .when(has("script") || used("script_env"), (el) => el.child(field("script_env", "Script environment", "Names of variables it is given, separated by commas"))),
      )
      .child(
        SettingsGroup.new("Limits")
          .child(field("timeout", "Timeout", "20m, 2h", SHORT))
          .child(field("max_turns", "Max turns", "", SHORT))
          .child(field("max_cost", "Max cost", "US dollars per run, e.g. 0.50", SHORT))
          .when(has("script") || used("script_timeout"), (el) => el.child(field("script_timeout", "Script timeout", "5m", SHORT)))
          .when(has("handoff") || used("max_sessions"), (el) => el.child(field("max_sessions", "Handoff sessions", "How many it opens at most, 1 to 20", SHORT))),
      ),
  );
}

// ---- all of it ----

/** `title`: what the page around it does not say. */
function editor(/** @type {JobForm} */ form, /** @type {{ title?: string, save: string, cancel: (cx: any) => void, more?: any[], compact?: boolean }} */ { title = "", save, cancel, more = [], compact = false }) {
  const { primary, surface } = form.cx.theme().colors;
  const errors = formErrors(form.values());
  const at = form.chosen();
  const nameless = form.tried && errors.name;
  const choosing = compact && form.showSteps;
  const keys = div().size_full().track_focus(form.keys);
  // Escape in the dialog is the dialog's own
  keys.on_key_down((event, cx) => (event.keystroke === "escape" && !title ? (cx.stop_propagation(), cancel(cx)) : form.key(event, cx)));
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
          .child(div().flex_1().flex_basis(152).min_w_0().child(Input.new(form.name).label("Name").invalid(!!nameless)))
          .children([form.stale() ? Button.new("job-form-reload").label("Load the note again").on_click((_, cx) => form.reload(cx)) : null, ...more].filter(Boolean))
          .child(Row.new().spacing("sm")
            .child(Button.new("job-form-cancel").label("Cancel").on_click((_, cx) => void cancel(cx)))
            .child(Button.new("job-form-save").label(save).tooltip("⌘↩").variant("primary").loading(form.sending).on_click((_, cx) => form.submit(cx)))),
      )
      .when(form.refusal || nameless, (el) => el.child(Row.new().flex_none().inset("lg", "xs").child(Text.new(form.refusal || errors.name).size("sm").ink("danger").wrap())))
      .child(Divider.new())
      .when(compact, (el) => el.child(Row.new().flex_none().inset("md", "xs")
        .child(Button.new("job-form-choose").label(choosing ? "Back to editor" : "Steps and settings").icon(choosing ? "arrow-left" : "sliders-horizontal").variant("ghost")
          .on_click((_, cx) => ((form.showSteps = !form.showSteps), cx.notify())))))
      .child(
        div()
          .flex()
          .flex_1()
          .min_h_0()
          .when(!compact || choosing, (el) => el.child(rail(form, errors, compact)))
          .when(!compact, (el) => el.child(Divider.new().vertical()))
          .when(!choosing, (el) => el.child(div().flex_1().min_w_0().h_full().child(at < 0 ? settings(form, errors) : step(form, errors, at)))),
      ),
  );
}

/** The dialog of a new job. @param {(cx: any) => void} closed */
export const dialog = (/** @type {JobForm} */ form, closed) => {
  const name = form.note ? "Edit job" : "New job";
  return frame(form.overlay, name, "settings")
    .on_submit((cx) => form.submit(cx))
    .on_close((_, cx) => void closed(cx))
    .child(editor(form, { title: name, save: form.note ? "Save" : "Create job", cancel: () => form.overlay.close() }));
};

/** The job that is edited, in the room of the page. */
export const inline = (/** @type {JobForm} */ form, /** @type {(cx: any) => void} */ cancel, /** @type {(cx: any) => void} */ asNote, compact = false) =>
  editor(form, { save: "Save", cancel, compact, more: [press("job-form-note", "file-text", "Edit as note", asNote)] });
