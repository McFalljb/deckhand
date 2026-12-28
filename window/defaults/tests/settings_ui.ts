// What Settings draws with in its tests: a `deckhand-ui` that writes down what it is told, with layers, states and timers
// that behave as the window's do. It has no core: settings_core.ts brings that.
//
// Not a test file itself.

import type { Drawn } from "./load";

export function element(component: string, args: any[]): any {
  if (component === "SettingRow" && !args[2]?.drawn) throw new Error(`SettingRow ${args[0]} was given ${args[2]} for its control`); // as the real one
  const drawn: Drawn = { component, args, calls: [] };
  const self: any = new Proxy({}, {
    get: (_, name) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        drawn.calls.push({ name: String(name), args: given });
        // as strict as the real one: elements, not lists in lists or what `cond &&` leaves
        if (name === "on_close" && args[0]?.kind === "OverlayState") args[0].left = given[0];
        for (const child of name === "child" ? given : name === "children" ? given[0] : []) if (!child?.drawn) throw new Error(`${component}.${String(name)} was given ${child}`);
        if (name === "when" && given[0]) given[1](self);
        return self;
      },
  });
  return self;
}

export function state(kind: string, args: any[]) {
  const initial = { InputState: args[1], TextAreaState: args[1], CodeEditorState: args[2], SelectState: args[2], InlineEditState: args[1] }[kind] ?? "";
  const heard: Record<string, ((event: any, cx: any) => void)[]> = {};
  const self: any = {
    kind, args, focused: 0,
    focus: () => void self.focused++,
    options: kind === "SelectState" ? (args[0] ?? []).map((value: string, i: number) => ({ value, label: args[1]?.[i] ?? value })) : [],
    current: initial,
    fire: (event: string) => (heard[event] ?? []).forEach((handler) => handler({}, cx)),
    value: () => self.current,
    set_value(value: string) {
      if (typeof value !== "string") throw new Error(`${kind} takes text, not ${typeof value}`);
      // mirror real GPUI SelectState: unknown values not in options clear selection
      if (kind === "SelectState" && !self.options.some((opt: any) => opt.value === value)) {
        self.current = "";
        return;
      }
      self.current = value;
      self.fire("change");
    },
    set_options: (options: any[]) => void (self.options = options),
    on: (event: string, handler: (event: any, cx: any) => void) => (heard[event] ??= []).push(handler) > 0,
    ...(kind === "InlineEditState" && {
      edit() {
        if (layers.some((layer) => layer.owner === self)) return;
        if (layers.at(-1)?.owner.kind === kind) layers.pop();
        layers.push({ owner: self, dirty: false });
      },
      cancel: () => dismiss(self),
      type: (text: string) => void (layers.find((layer) => layer.owner === self)!.dirty = text !== self.current),
    }),
  };
  if (kind === "OverlayState") Object.defineProperties(self, Object.getOwnPropertyDescriptors(overlay(() => self)));
  return self;
}

/** The window's layers, bottom first, and the one the user is asked about ("Discard changes?"): `overlay.rs` of deckhand-kit. */
export let layers: { owner: any; dirty: boolean }[] = [];
export let question: any = null;
/** Takes out the layer of one owner, whatever it holds, and none over it; a question goes with the last draft it was about. */
export function dismiss(owner: any) {
  const at = layers.findIndex((layer) => layer.owner === owner);
  if (at < 0) return;
  layers.splice(at, 1);
  const asked = layers.findIndex((layer) => layer.owner === question);
  if (asked < 0 || !layers.slice(asked).some(({ dirty }) => dirty)) question = null;
  queueMicrotask(() => owner.gone?.(false));
}
export function overlay(self: () => any) {
  let open = false; // until it is told that it closed, which is after what runs now
  const at = () => layers.findIndex((layer) => layer.owner === self());
  const blocked = () => layers.slice(at() + 1).some(({ dirty }) => dirty);
  const end = (committed: boolean) => {
    question = null;
    for (const { owner } of layers.splice(at()).reverse()) queueMicrotask(() => owner.gone?.(committed && owner === self()));
    return true;
  };
  return {
    get dirty() {
      return layers[at()]?.dirty ?? false;
    },
    open() {
      if (open) return;
      open = true;
      question = null;
      layers.push({ owner: self(), dirty: false });
    },
    close: () => void (at() >= 0 && (layers[at()].dirty || blocked() ? (question = self()) : end(false))),
    dismiss: () => dismiss(self()),
    commit: () => at() >= 0 && !blocked() && end(true),
    is_open: () => open,
    set_dirty: (dirty: boolean) => void (at() >= 0 && (layers[at()].dirty = dirty)),
    gone(committed: boolean) {
      open = false;
      self().left?.(committed, cx);
    },
  };
}

export let notified = 0;
export let failed: any[] = [];
export let copied: string[] = [];
export const cx: any = {
  theme: () => ({ colors: { primary: "primary", surface: "surface", background: "background" } }),
  notify: () => void notified++,
  spawn: (work: (cx: any) => Promise<void>) => void work(cx).catch((error) => failed.push(error)),
  sleep: () => new Promise((done) => setImmediate(done)),
  write_to_clipboard: (text: string) => void copied.push(text),
  timer: { after: (ms: number, run: () => void) => (timers.push({ ms, run }), { cancel: () => void (timers = timers.filter((one) => one.run !== run)) }) },
};
/** What waits for its time: a test says when that comes. */
export let timers: { ms: number; run: () => void }[] = [];

/** What a test sets anew. */
export function put(values: Partial<{ notified: number; failed: any[]; copied: string[]; timers: typeof timers; layers: typeof layers; question: any }>) {
  ({ notified, failed, copied, timers, layers, question } = { notified, failed, copied, timers, layers, question, ...values });
}
export const fresh = () => put({ notified: 0, failed: [], copied: [], timers: [], layers: [], question: null });
