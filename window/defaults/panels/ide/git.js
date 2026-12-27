// The drawer's git: how the branch stands, the button for the next step, what is done with branches, and what is
// said when git refuses. The window runs git (`git`, `window/src/git/act.rs`), and only for a press: nothing here
// is fetched, pulled or pushed by itself, forced, or stashed.
//
// Whatever the user may press keeps the state it was drawn from, and `start` takes that: a menu or a dialog is of
// one checkout as it was then, and does nothing in another, or once that is different (`seen`).

import { Button, CommandPalette, ConfirmModal, Divider, FormModal, IconButton, Input, InputState, OverlayState, PaletteState, Row, ScrollArea, Select, SelectState, Stack, Text } from "deckhand-ui";
import { git, look, run, setUi, store, toast } from "deckhand";
import { isOffline } from "../settings/model.js";
import { can } from "./send.js";
import { offer } from "./checkouts.js";
import { WAYS, agentsIn, counted, distance, fileWords, headOf, waysOf } from "./git_model.js";
import { baseName, sessionHere } from "./model.js";

/** So many branches a new one can start at. */
const STARTS_MAX = 300;
const HERE = "here";

/** The doing of each request, while it runs; what is said when it could not be done; and, where it changes files, what does it all the same while an agent is at work on them. */
const DOES = {
  fetch: ["Fetching", "The fetch failed"],
  push: ["Pushing", "The push failed"],
  delete: ["Deleting", "The branch was not deleted"],
  pull: ["Pulling", "The pull failed", "Pull anyway"],
  switch: ["Switching", "The branch was not switched", "Switch anyway"],
  create: ["Switching", "The branch was not made", "Switch anyway"],
  join: ["Joining", "The commits were not joined", "Join anyway"],
  abort: ["Aborting", "It could not be aborted", "Abort anyway"],
};

/** What is said of what was done when it cannot be told what is there since. */
const DONE = { fetch: "Fetched", pull: "Pulled", push: "Pushed" };

export class Git {
  /** In the view's `init`. @param {import("gpui-kit").AsyncContext} cx one that is good across an `await` @param {{ send: typeof import("./send.js").send, root: () => string, moved: () => void }} ide `moved`: the checkout is on another commit or branch */
  constructor(cx, ide) {
    this.cx = cx;
    this.ide = ide;
    /** @type {import("./git_model.js").GitState | null} */
    this.state = null;
    this.of = ""; // the folder it is of
    /** What git does now in each checkout. @type {Map<string, { what: string, on: string, part: number | null, net: boolean }>} */
    this.running = new Map();
    /** The checkouts whose push was refused for what the other side has, and the commit each was on. @type {Map<string, string | null>} */
    this.refusals = new Map();
    this.menu = PaletteState.new("Fetch, pull or push");
    this.goners = PaletteState.new("Delete a merged branch");
    /** @type {import("./checkouts.js").Item[]} */
    this.items = [];
    /** @type {import("./checkouts.js").Item[]} */
    this.gone = [];
    /** What the user is asked before it is done: `{ request, state, title, message, label }`. */
    this.asked = null;
    this.asking = OverlayState.new("modal");
    /** Why something was not done, and the way on. @type {{ title: string, kind: string, why: string, said?: string, files?: string[], state: import("./git_model.js").GitState } | null} */
    this.trouble = null;
    this.telling = OverlayState.new("modal");

    this.naming = OverlayState.new("modal");
    this.name = InputState.new("feat/name");
    this.from = SelectState.new([HERE], ["Start here"], HERE);
    this.problem = "";
    this.checking = null;
    /** What a new branch is made in, and what it can start at. @type {{ state: import("./git_model.js").GitState, starts: import("./git_model.js").Branch[] } | null} */
    this.making = null;
    /** Git's word on the checkout while it is waited for: `{ look, done }`. */
    this.reading = null;
    this.unread = ""; // why there is none
    this.name.on("change", (_, cx) => void this.checkName(cx));
  }

  // ---- how it stands ----

  /** Has it read again: the user's own machine is asked, never the other side. */
  refresh() {
    const root = this.ide.root();
    if (this.of !== root) {
      this.reading?.look.stop();
      this.reading = null;
      this.leave();
      this.take(null, root);
    }
    if (!root) return Promise.resolve();
    if (!this.reading) {
      const look = this.look({ type: "git_state", root });
      const reading = { look, done: look.next().then((said) => this.heard(reading, said, root)) };
      this.reading = reading;
    }
    return this.reading.done;
  }

  heard(reading, said, root) {
    if (this.reading !== reading) return;
    this.reading = null;
    this.unread = said?.error ?? "";
    // (git may be slow for once: what is known stays until it says something else)
    if (said && !said.error) this.take(said.state ?? null, root);
  }

  /** How the checkout on screen stands now: a menu of what is known may be hours old. */
  async known() {
    await this.refresh();
    return this.of === this.ide.root() ? this.state : null;
  }

  /** Another checkout is on screen: what was asked about this one is asked no more. */
  leave() {
    for (const layer of [this.asking, this.telling, this.naming]) layer.dismiss();
    this.checking?.stop();
    [this.asked, this.trouble, this.making, this.checking, this.items, this.gone] = [null, null, null, null, [], []];
  }

  /** (A copy of this panel in the user's own folder may be of a window that has none of it.) @param {Parameters<typeof look>[0]} request */
  look(request) {
    try {
      return look(request);
    } catch {
      return { next: async () => null, stop() {} };
    }
  }

  take(state, of) {
    if (of === this.of && JSON.stringify(state) === JSON.stringify(this.state)) return;
    const moved = of === this.of && this.state !== null && (state?.head !== this.state.head || state?.branch !== this.state.branch);
    [this.state, this.of] = [state, of];
    if (moved) this.ide.moved();
    this.cx.notify();
  }

  busy() {
    return (this.state && this.running.get(this.state.root)) ?? null;
  }

  waysOf(state) {
    return waysOf(state, this.refusals.has(state.root) && this.refusals.get(state.root) === state.head);
  }

  isHere(root) {
    return this.state?.root === root && this.of === this.ide.root();
  }

  // ---- doing something ----

  /** The agents at work in the checkout, in words; `""`: none is. */
  atWork(root) {
    const agents = agentsIn(store.getState(), root);
    if (agents.length === 0) return "";
    const names = agents.slice(0, 3).map((one) => `“${one.title}”`).join(", ");
    return `${names}${agents.length > 3 ? ` and ${agents.length - 3} more` : ""} ${agents.length === 1 ? "is" : "are"} working in this checkout.`;
  }

  /**
   * Asks first when an agent works on the files that would change; `what` changes them. From a press alone: the
   * window takes it from nothing else. @param {import("./git_model.js").GitState} state as it was when the user saw what they pressed
   */
  start(state, does, what = "") {
    const request = { ...does, root: state.root, seen: state.seen };
    const working = what && this.atWork(state.root);
    if (!working) return this.go(request, state);
    this.ask({ request, state, title: "An agent is at work here", message: `${working} ${what} changes the files it works on.`, label: DOES[does.do][2] });
  }

  ask(asked) {
    this.asked = asked;
    this.asking.open();
    this.cx.notify();
  }

  go(request, state) {
    const { root } = state;
    if (isOffline(store.getState())) return void toast("Deckhand is not connected", "warning");
    if (!this.isHere(root)) return void toast(`This was about ${baseName(root)}, which is not on screen any more: nothing was done`, "info");
    if (this.running.has(root)) return void toast("Git is still at work here", "info");
    const [on] = DOES[request.do];
    const doing = { what: request.do, on: request.do === "push" && state.unpushed === null ? WAYS.publish.on : on, part: null, net: ["fetch", "pull", "push"].includes(request.do) };
    let own;
    try {
      own = git(request);
    } catch (error) {
      return void toast(String(error instanceof Error ? error.message : error), "danger");
    }
    this.running.set(root, doing);
    this.cx.notify();
    void this.follow(own, request, state);
  }

  /** What it says until it ends, whatever is on screen by then. */
  async follow(own, request, before) {
    const { root } = before;
    let said = null;
    for (let next; (next = await own.next()); ) {
      if (next.progress !== undefined) {
        const doing = this.running.get(root);
        if (doing) doing.part = next.progress;
        this.cx.notify();
      } else said = next;
    }
    this.running.delete(root);
    this.cx.notify();
    if (!said) return;
    const here = this.isHere(root);
    if (said.state && here) this.take(said.state, this.of);
    const where = here ? "" : ` in ${baseName(root)}`;
    if (said.ok) this.did(request, before, said.state, said.to, where);
    else this.refused(request, before, said, where);
    if (!said.state && here) void this.refresh();
  }

  /** `after`: how it stands since; none, when git did not say. */
  did(request, before, after, to, where) {
    if (request.do === "pull" || request.do === "fetch") this.refusals.delete(before.root);
    if (!after && DONE[request.do]) return toast(`${DONE[request.do]}${where}`, "success");
    const upstream = after?.upstream;
    if (request.do === "push") toast(`Pushed to ${to}${where}`, "success");
    else if (request.do === "pull") toast(after.head === before.head ? `Nothing new on ${upstream}${where}` : `Pulled ${upstream}${where}`, after.head === before.head ? "neutral" : "success");
    else if (request.do === "delete") toast(`${request.branch.ref.replace("refs/heads/", "")} is deleted${where}`, "success");
    else if (request.do === "fetch") {
      // (of the branch it follows alone it is known what is new)
      const same = upstream && upstream === before.upstream;
      const more = after.behind - before.behind;
      const news = !same ? "" : after.seen.upstream?.at === before.seen.upstream?.at ? `: nothing new on ${upstream}` : more > 0 ? `: ${counted(more, "new commit")} on ${upstream}` : `: ${upstream} is another now`;
      toast(`Fetched ${request.seen.remote}${where}${news}`, "neutral");
    }
  }

  /** `where`: it was in a checkout that is not on screen now. Then it is told, and no dialog opens over this one. */
  refused(request, before, said, where) {
    const [, title] = DOES[request.do];
    if (said.kind === "stopped") return toast(`Stopped${where}`, "neutral");
    if (said.kind === "pull_first") {
      this.refusals.set(before.root, before.head);
      return toast(`${before.target} has commits that are not here${where}. Pull first.`, "warning");
    }
    if (where) return toast(`${title}${where}: ${said.why}`, "warning");
    if (said.kind === "moved") return toast(said.why, "warning");
    if (said.kind === "conflict") {
      if (store.getState().ui.ide_open) setUi({ ide_tab: "changes" });
      return toast(said.why, "warning");
    }
    this.trouble = { ...said, title, state: said.state ?? before };
    this.telling.open();
    this.cx.notify();
  }

  // ---- the menu ----

  /** Does what `waysOf` lists of a state. */
  goWay(state, { way }) {
    if (way === "pull") this.start(state, { do: "pull" }, "Pulling");
    else this.start(state, { do: way === "publish" ? "push" : way });
  }

  openMenu() {
    const { state } = this;
    if (!state) return toast(this.unread || "This folder is not in a Git repository", "info");
    const section = headOf(state);
    const ways = this.waysOf(state).map((one) => ({ id: one.way, label: WAYS[one.way].label, detail: one.tip, section, on: () => this.goWay(state, one) }));
    const none = state.remotes.length === 0 ? "No remote" : state.why;
    this.items = [
      ...(none ? [{ id: "none", label: none, section, disabled: true, on() {}, ...(state.remotes.length === 0 && { detail: "Add one in a terminal: git remote add origin <address>" }) }] : []),
      ...(state.doing ? [this.abortItem(state, section)] : []),
      ...ways,
      { id: "terminal", label: "Open a terminal", detail: "For anything else", section, disabled: !can("shell.open") || !sessionHere(store.getState()), on: () => this.terminal(state.root) },
    ];
    offer(this.menu, this.items);
  }

  abortItem(state, section) {
    const { doing } = state;
    const ours = doing === "merge" || doing === "rebase";
    return { id: "abort", label: ours ? `Abort the ${doing}` : `A ${doing} is not finished`, detail: ours ? "Back to before it" : "Finish it in a terminal", section, disabled: !ours, on: () => this.askAbort(state) };
  }

  askAbort(state) {
    const { doing } = state;
    const message = [`Everything goes back to before the ${doing}. What was done to settle its conflicts is lost.`, this.atWork(state.root)].filter(Boolean).join(" ");
    this.ask({ request: { do: "abort", root: state.root, seen: state.seen }, state, title: `Abort the ${doing}?`, message, label: `Abort the ${doing}`, danger: true });
  }

  terminal(cwd) {
    const state = store.getState();
    if (sessionHere(state)) void this.ide.send({ type: "shell.open", session: state.views.desk.session, folder: cwd });
  }

  // ---- branches ----

  switchTo(state, branch) {
    this.start(state, { do: "switch", branch: asSeen(branch) }, `Switching to ${branch.name}`);
  }

  /** One of the other side's gets a branch of its own here, which follows it. */
  switchToRemote(state, branch) {
    this.start(state, { do: "create", name: branch.own, from: asSeen(branch), follows: true }, `Switching to ${branch.name}`);
  }

  startNew(state, branches) {
    const starts = branches.filter((one) => !one.here).slice(0, STARTS_MAX);
    this.making = { state, starts };
    this.from.set_options([{ value: HERE, label: `Start here (${headOf(state)})` }, ...starts.map((one) => ({ value: one.ref, label: `Start at ${one.name}` }))]);
    this.from.set_value(HERE);
    this.name.set_value("");
    this.problem = "";
    this.naming.open();
    this.name.focus();
    this.cx.notify();
  }

  /** Git says whether it takes the name, as it is typed. */
  async checkName(cx) {
    this.checking?.stop();
    const name = this.name.value().trim();
    this.problem = "";
    cx.notify();
    this.checking = null;
    if (!name || !this.making) return;
    const checking = this.look({ type: "git_name", root: this.making.state.root, name });
    this.checking = checking;
    const said = await checking.next();
    if (this.checking !== checking) return;
    this.checking = null;
    this.problem = said?.problem ?? said?.error ?? "";
    this.cx.notify();
  }

  create() {
    const name = this.name.value().trim();
    const { making } = this;
    if (!name || this.problem || this.checking || !making) return;
    const from = making.starts.find((one) => one.ref === this.from.value());
    this.naming.commit();
    // (from here every file stays as it is)
    if (from) this.start(making.state, { do: "create", name, from: asSeen(from) }, `Switching to ${name}`);
    else this.start(making.state, { do: "create", name });
  }

  offerMerged(state, merged) {
    const section = `All in ${headOf(state)}`;
    this.gone = merged.map((one) => ({ id: one.ref, label: one.name, detail: one.subject, section, on: () => this.start(state, { do: "delete", branch: asSeen(one) }) }));
    // once the menu this was chosen in is gone
    void Promise.resolve().then(() => offer(this.goners, this.gone));
  }

  // ---- drawing ----

  /** Beside the branch: how far it is from the other side, and the next step. @returns {import("gpui-kit").Element[]} */
  bar() {
    const { state } = this;
    if (!state) return [];
    const doing = this.busy();
    if (doing) {
      const words = doing.part === null ? `${doing.on}…` : `${doing.on} ${doing.part}%`;
      return [
        Text.new(words).size("sm").ink("muted").flex_none(),
        ...(doing.net ? [IconButton.new("git-stop", "close", `Stop ${doing.on.toLowerCase()}`).size("sm").variant("ghost").on_click(() => void git({ do: "stop", root: state.root }))] : []),
      ];
    }
    if (isOffline(store.getState())) return [];
    const [next] = this.waysOf(state);
    const far = distance(state, next?.way);
    const more = IconButton.new("git-more", "ellipsis", "Fetch, pull or push").size("sm").variant("ghost").on_click(() => this.openMenu());
    return [
      ...(far ? [Text.new(far).size("xs").ink("muted").mono().flex_none()] : []),
      ...(next ? [this.step(state, next)] : []),
      more,
    ];
  }

  step(state, next) {
    const { icon, label } = WAYS[next.way];
    const go = () => this.goWay(state, next);
    if (next.way === "fetch") return IconButton.new("git-next", icon, `Fetch: ${next.tip[0].toLowerCase()}${next.tip.slice(1)}`).size("sm").variant("ghost").on_click(go);
    return Button.new("git-next").label(next.count > 0 ? `${label} ${next.count}` : label).icon(icon).tooltip(next.tip).size("sm").variant("secondary").on_click(go);
  }

  /** Under the title while git is in the middle of something. @returns {import("gpui-kit").Element[]} */
  notice() {
    const { state } = this;
    if (!state?.doing) return [];
    const { doing, conflicts } = state;
    const name = `${doing[0].toUpperCase()}${doing.slice(1)}`;
    return [
      Row.new()
        .flex_none()
        .spacing("xs")
        .inset("md", "xs")
        .child(Text.new(conflicts > 0 ? `${name}: ${counted(conflicts, "file")} in conflict` : `${name} is not finished`).size("sm").ink("warning").flex_1().min_w_0())
        .when(doing === "merge" || doing === "rebase", (row) => row.child(Button.new("git-abort").label("Abort").size("sm").variant("ghost").disabled(this.busy() !== null).on_click(() => this.askAbort(state)))),
      Divider.new(),
    ];
  }

  layers() {
    const chosen = (items) => (id, cx) => void items().find((one) => one.id === id && !one.disabled)?.on(cx);
    const { asked } = this;
    const name = this.name.value().trim();
    return [
      CommandPalette.new(this.menu).on_run(chosen(() => this.items)),
      CommandPalette.new(this.goners).on_run(chosen(() => this.gone)),
      ConfirmModal.new(this.asking, asked?.title ?? "", asked?.message ?? "")
        .confirm_label(asked?.label ?? "Go on")
        .danger(asked?.danger === true)
        .on_confirm(() => void (asked && this.go(asked.request, asked.state))),
      FormModal.new(this.naming, "New branch")
        .width(440)
        .submit_label("Create branch")
        .submit_disabled(name === "" || this.problem !== "" || this.checking !== null)
        .on_submit(() => this.create())
        .child(Input.new(this.name).label("Name").invalid(this.problem !== ""))
        .when(this.problem !== "", (form) => form.child(Text.new(this.problem).size("sm").ink("danger")))
        .child(Select.new(this.from).label("Start from")),
      this.told(),
    ];
  }

  /** Why git refused, which files it is about, and what gets the user on. */
  told() {
    const { title = "", kind = "", why = "", said = "", files = [], state } = this.trouble ?? {};
    const form = (heading, text) => FormModal.new(this.telling, heading).width(520).child(Text.new(text).ink("secondary").wrap());
    const list = (lines) => ScrollArea.new("git-lines").max_h(200).flex_none().child(Stack.new().spacing("xxs").children(lines.map((line) => Text.new(line).size("sm").mono().wrap())));
    const close = () => void this.telling.commit();
    if (kind === "apart") {
      const joins = (how) => () => {
        close();
        this.start(state, { do: "join", how }, how === "merge" ? "Merging" : "Rebasing");
      };
      return form("Both sides have commits", `${state.branch} has ${counted(state.ahead, "commit")} of its own, and ${state.upstream} has ${state.behind}. A merge keeps them as they are and adds one that joins them. A rebase makes yours anew, on top of theirs.`)
        .footer_action(Button.new("git-rebase").label("Rebase").size("lg").on_click(joins("rebase")))
        .submit_label("Merge")
        .on_submit(joins("merge"));
    }
    if (kind === "unsaved")
      return form(title, "These files have text that is not saved:")
        .child(list(fileWords(files)))
        .submit_label("Save all")
        .on_submit(() => (close(), run("save_all")));
    if (kind === "in_the_way")
      return form(title, "It would write over what is not committed in these files. Commit it, or revert it, first:")
        .child(list(fileWords(files)))
        .submit_label("Show changes")
        .on_submit(() => (close(), setUi({ ide_open: true, ide_tab: "changes" })));
    const here = sessionHere(store.getState());
    if (kind === "would_lose")
      return form(title, `${why}:`)
        .child(list(fileWords(files)))
        .child(Text.new("Keep them somewhere else first, or finish this in a terminal.").ink("secondary").wrap())
        .submit_label(here ? "Open a terminal" : "Close")
        .on_submit(() => (close(), here && this.terminal(state.root)));
    const signs = kind === "sign_in";
    return form(signs ? "Git needs to sign in" : title, signs ? "The other side wants a password or a key that git does not have here. Sign in once in a terminal: git keeps it for the next time." : said.includes(why) ? "Git says:" : why)
      .when(said !== "", (it) => it.child(list(said.split("\n"))))
      .submit_label(here ? "Open a terminal" : "Close")
      .on_submit(() => (close(), here && this.terminal(state.root)));
  }
}

/** A branch as the user chose it: the window looks whether it is there still. */
const asSeen = ({ ref, commit }) => ({ ref, commit });
