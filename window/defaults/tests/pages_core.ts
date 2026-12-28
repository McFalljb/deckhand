// The Services page and the Dry Docks on the test core that all panels have (core.ts: Deckhand's own engine): what a test
// presses, and what is on screen. What there is to see is each test file's own.
//
//   await start(Services, { services: … });   core.on("service.logs", () => LATER);   await press("service-logs");
//
// Not a test file itself.

import { readdirSync, readFileSync } from "node:fs";
import type { Views } from "../../../schema/v2/protocol.gen.js";
import { standIn } from "./core";
import { all, Background, COMPONENTS, type Drawn, last, load, made, ROOT, STATES } from "./load";
import { cx as plainCx, element, failed, fresh, put, state as plain, timers } from "./settings_ui";
export { LATER, refuse } from "./core";
export { copied, timers } from "./settings_ui";

type Rig = Awaited<ReturnType<typeof standIn>>;
let rig: Rig = await standIn(); // (the first takes a second to start, which is no test's)
export let core: Rig["core"];
export let link: Rig["link"];
export let store: Rig["store"];
export let view: any;
/** What was sent, in order; and what was said. */
export let sent: any[] = [];
export let toasts: string[] = [];
/** How often a change drew it again. */
export let redrawn = 0;
/** What the Mac's own chooser answers. */
export const own: { folder: string | null } = { folder: null };

export const cx: any = { ...plainCx, stop_propagation() {} };
/** A field that was let go is not used again: the window throws at that. */
function state(kind: string, args: any[]) {
  const self = plain(kind, args);
  const { value } = self;
  self.release = () => {
    self.released = true;
    self.value = () => { throw new Error(`${kind} was released`); };
  };
  return Object.assign(self, { value, released: false });
}
export const setUi = (partial: object) => rig.store.setState((now) => ({ ui: Object.fromEntries(Object.entries({ ...now.ui, ...partial }).filter(([, value]) => value != null)) }));
const asks = (request: any) => (sent.push(request), rig.deckhand.command(request));
const deckhand = {
  setUi,
  get store() { return rig.store; },
  get command() { return asks; },
  watch(select: any, equality: any = Object.is) {
    rig.store.subscribeWithSelector(select, () => void redrawn++, equality);
    return rig.deckhand.watch(select, equality);
  },
  toast: (said: string) => void toasts.push(said),
  pickFolder: async () => own.folder,
};
// (loaded once: which core it is on is looked up at each use)
export const [{ default: Services, ...services }, { default: DryDocks, ...docks }] = await load(
  { "gpui-kit": { Background, View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand, "../../lib/store.js": { shallow: rig.lib.shallow } },
  "panels/services/main.js", "panels/dry_dock/main.js",
);

/** What waits for its time, now: what is only put off to after a draw, or (`later`) all of it. */
async function due(later: boolean) {
  const now = timers.filter(({ ms }) => later || ms === 0);
  put({ timers: timers.filter((one) => !now.includes(one)) });
  for (const { run } of now) run();
}
/** All that was started comes to its end, and what comes of it is drawn. */
export async function settle() {
  for (let turn = 0; turn < 3; turn++) {
    all(view.render(cx));
    await due(false);
    await new Promise((done) => setImmediate(done));
    await rig.settle();
  }
  if (failed.length > 0) throw failed.shift();
  view.render(cx);
}
/** Time goes on, until what waits for it was done. */
export const tick = async () => (await due(true), await settle());
/** These views are like this now; the others stay. */
export async function show(views: { [view: string]: any }) {
  core.show(views as any);
  await settle();
}
/** The link to the core goes, or is there again. */
export const connected = async (is: boolean) => (setUi({ core: { state: is ? "connected" : "offline" } }), await settle());

/** `undefined`: a view that isn't read yet. */
export async function start(Panel: any, views: { [view: string]: any } = {}, ui: object = {}, before: () => void = () => {}) {
  fresh();
  [sent, toasts, own.folder] = [[], [], null];
  rig = await standIn({ views: Object.fromEntries(Object.entries(views).filter(([, one]) => one !== undefined)) as Views });
  ({ core, link, store } = rig);
  const { desk, navigation } = views;
  core.on("view.left_tab", ({ tab }) => (core.show({ desk: { ...desk, left_tab: tab } }), {}));
  core.on("view.focus", ({ widget }) => (core.show({ navigation: { ...navigation, focus: widget || undefined } }), {}));
  before();
  setUi(ui);
  view = new Panel();
  view.init(undefined, cx);
  await settle();
  redrawn = 0;
}

// ---- what is on screen ----

export const draw = (): Drawn[] => all(view.render(cx));
export const named = (component: string) => draw().filter((one) => one.component === component);
/** Everything that is said: texts, titles, labels, pills. */
export const said = () => draw().flatMap((one) => [...one.args, ...one.calls.flatMap((call) => call.args)]).filter((value) => typeof value === "string");
export const controls = () => draw().filter((one) => ["Button", "IconButton"].includes(one.component));
export const ids = (): string[] => controls().map((one) => one.args[0]);
export const control = (id: string) => controls().find((one) => one.args[0] === id);
export const isOff = (id: string) => last(control(id), "disabled") ?? false;
/** As the window calls a handler: a promise from one is refused. */
export async function does(handler: any, ...args: any[]) {
  if (handler(...args, cx) instanceof Promise) throw new Error("a handler answers a promise");
  await settle();
}
/** Presses a control that can be pressed, and gives what that sent. */
export async function press(id: string) {
  if (!control(id)) throw new Error(`no control ${id} among ${ids().join(", ")}`);
  if (isOff(id)) throw new Error(`${id} can't be pressed`);
  const before = sent.length;
  await does(last(control(id), "on_click"), {});
  return sent.slice(before);
}
/** The rows that can be pressed, by their labels. */
export const rows = (): string[] => named("Row").filter((one) => last(one, "on_click") && last(one, "disabled") !== true).map((one) => last(one, "label"));
export async function click(label: string) {
  const row = named("Row").find((one) => last(one, "label") === label);
  if (!row || last(row, "disabled")) throw new Error(`no row ${label} in ${rows().join(" | ")}`);
  await does(last(row, "on_click"), {});
}
/** Sends the form that is open, as its button does. */
export async function submit() {
  const [form] = named("FormModal");
  if (last(form, "submit_disabled") || last(form, "submitting")) throw new Error("it cannot be submitted");
  const before = sent.length;
  await does(last(form, "on_submit"));
  return sent.slice(before);
}
/** Agrees to what a question asks: the window closes it first. */
export async function agree() {
  const [question] = named("ConfirmModal");
  question.args[0].commit();
  await does(last(question, "on_confirm"));
}
/** The icons that are in the window: the library's, and Deckhand's own. */
const ICONS = new Set([...readFileSync(`${ROOT}tests/library-icons.txt`, "utf8").split("\n"), ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))]);
/** Those that are drawn and aren't there. */
export const noIcons = () => draw().flatMap((one) => (one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : one.calls.filter(({ name }) => name === "icon").map(({ args }) => args[0]))).filter((icon) => !ICONS.has(icon));
/** Presses each control and each row that there is, always from the same start. What the protocol doesn't have fails there. */
export async function pressAll(look: () => Promise<void>) {
  await look();
  const [buttons, labels] = [ids().filter((id) => !isOff(id)), rows()];
  const types = new Set<string>();
  for (const go of [...buttons.map((id) => () => press(id)), ...labels.map((label) => () => click(label))]) {
    await look();
    await go();
    for (const { type } of sent) types.add(type);
  }
  return { types, buttons };
}
/** The ids that two controls share, and the states that two places have. */
export function twice() {
  const drawn = draw(), all = [ids(), drawn.flatMap((one) => one.args).filter((given) => STATES.includes(given?.kind))] as any[][];
  return all.flatMap((list) => list.filter((one, i) => list.indexOf(one) !== i));
}
