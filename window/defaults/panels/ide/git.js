// The drawer's git: how the branch stands, the button for the next step, what is done with branches, and what is
// said when git refuses. The window runs git (`git`, `window/src/git/act.rs`), and only for a press: nothing here
// is fetched, pulled or pushed by itself, forced, or stashed.

import { Button, CommandPalette, ConfirmModal, Divider, FormModal, IconButton, Input, InputState, OverlayState, PaletteState, Row, ScrollArea, Select, SelectState, Stack, Text } from "deckhand-ui";
import { git, look, run, setUi, toast } from "deckhand";
import { store } from "../../lib/store.js";
import { titleOf } from "../sidebar/model.js";
import { offer } from "./checkouts.js";
import { WAYS, agentsIn, counted, distance, fileWords, headOf, localName, waysOf } from "./git_model.js";
import { sessionHere } from "./model.js";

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

export class Git {
  /** In the view's `init`. @param {any} cx one that is good across an `await` @param {{ send: (request: any) => Promise<any>, root: () => string, moved: () => void }} ide `moved`: the checkout is on another commit or branch */
  constructor(cx, ide) {
    this.cx = cx;
    this.ide = ide;
    /** @type {import("./git_model.js").GitState | null} */
    this.state = null;
    this.of = ""; // the folder it is of
    /** What git does now in each checkout. @type {Map<string, { what: string, on: string, part: number | null, net: boolean }>} */
    this.running = new Map();
    this.pullFirst = false;
    this.menu = PaletteState.new("Fetch, pull or push");
    this.goners = PaletteState.new("Delete a merged branch");
    /** @type {any[]} */
    this.items = [];
    /** @type {any[]} */
    this.gone = [];
    /** What the user is asked before it is done: `{ request, title, message, label }`. */
    this.asked = null;
    this.asking = OverlayState.new("modal");
    /** Why something was not done, and the way on. @type {any} */
    this.trouble = null;
    this.telling = OverlayState.new("modal");

    this.naming = OverlayState.new("modal");
    this.name = InputState.new("feat/name");
    this.from = SelectState.new([HERE], ["Start here"], HERE);
    this.problem = "";
    this.checking = null;
    this.reading = null;
    this.name.on("change", (_, cx) => void this.checkName(cx));
  }

  // ---- how it stands ----

  /** Has it read again: the user's own machine is asked, never the other side. */
  async refresh() {
    const root = this.ide.root();
    if (this.of !== root) {
      this.reading?.stop();
      this.reading = null;
      this.take(null, root);
    }
    if (!root || this.reading) return;
    const reading = this.look({ type: "git_state", root });
    this.reading = reading;
    const said = await reading.next();
    if (this.reading !== reading) return;
    this.reading = null;
    if (said) this.take(said.state ?? null, root);
  }

  /** (A copy of this panel in the user's own folder may be of a window that has none of it.) @param {any} request */
  look(request) {
    try {
      return look(request);
    } catch {
      return { next: async () => null, stop() {} };
    }
  }

  /** The top of the checkout on screen; `""`: it is in none. */
  async top() {
    const root = this.ide.root();
    return root ? ((await this.look({ type: "git_state", root }).next())?.state?.root ?? "") : "";
  }

  /** @returns {Promise<import("./git_model.js").Branch[]>} */
  async branches(root) {
    return (await this.look({ type: "git_branches", root }).next())?.branches ?? [];
  }

  take(state, of) {
    if (of === this.of && JSON.stringify(state) === JSON.stringify(this.state)) return;
    const moved = of === this.of && this.state !== null && (state?.head !== this.state.head || state?.branch !== this.state.branch);
    if (state?.head !== this.state?.head || (state?.behind ?? 0) > 0) this.pullFirst = false;
    [this.state, this.of] = [state, of];
    if (moved) this.ide.moved();
    this.cx.notify();
  }

  busy() {
    return (this.state && this.running.get(this.state.root)) ?? null;
  }

  // ---- doing something ----

  /** Asks first when an agent works on the files that would change; `what` changes them. From a press alone: the window takes it from nothing else. */
  start(request, what = "") {
    const { state } = this;
    if (!state || this.busy()) return;
    const agents = what ? agentsIn(store.getState(), state.root) : [];
    if (agents.length === 0) return this.go(request);
    const names = agents.slice(0, 3).map((one) => `“${titleOf(one)}”`).join(", ");
    const them = agents.length === 1 ? "it" : "them";
    const more = agents.length > 3 ? ` and ${agents.length - 3} more` : "";
    this.ask({ request, title: "An agent is at work here", message: `${names}${more} ${agents.length === 1 ? "is" : "are"} working in this checkout. ${what} changes the files under ${them}.`, label: DOES[request.do][2] });
  }

  ask(asked) {
    this.asked = asked;
    this.asking.open();
    this.cx.notify();
  }

  go(request) {
    const { state } = this;
    if (!state || this.busy()) return;
    const { root } = state;
    const [on] = DOES[request.do];
    const doing = { what: request.do, on: request.do === "push" && state.unpushed === null ? WAYS.publish.on : on, part: null, net: ["fetch", "pull", "push"].includes(request.do) };
    let own;
    try {
      own = git({ ...request, root });
    } catch (error) {
      return void toast(String(/** @type {any} */ (error)?.message ?? error), "danger");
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
      if (next.progress) {
        const doing = this.running.get(root);
        if (doing) doing.part = next.progress.part;
        this.cx.notify();
      } else said = next;
    }
    this.running.delete(root);
    this.cx.notify();
    if (!said) return;
    const here = this.state?.root === root;
    if (said.state && here) this.take(said.state, this.of);
    if (said.ok) this.did(request, before, said.state);
    else this.refused(request, before, said);
  }

  did(request, before, state) {
    const after = state ?? before;
    if (request.do === "push") toast(`Pushed to ${after.target ?? "the other side"}`, "success");
    else if (request.do === "fetch") toast(after.behind > 0 ? `${counted(after.behind, "new commit")} on ${after.upstream}` : "Nothing new", "neutral");
    else if (request.do === "pull") toast(after.head === before.head ? "Nothing new" : `Pulled ${after.upstream}`, after.head === before.head ? "neutral" : "success");
    else if (request.do === "delete") toast(`${request.branch} is deleted`, "success");
  }

  refused(request, before, said) {
    const state = said.state ?? before;
    const [, title] = DOES[request.do];
    if (said.kind === "stopped") return toast("Stopped", "neutral");
    if (said.kind === "pull_first") {
      this.pullFirst = true;
      return toast(`${state.target ?? "The other side"} has commits that are not here. Pull first.`, "warning");
    }
    if (said.kind === "conflict") {
      if (this.state?.root === state.root && store.getState().ui.ide_open) setUi({ ide_tab: "changes" });
      return toast(said.why, "warning");
    }
    this.trouble = { ...said, title, state };
    this.telling.open();
    this.cx.notify();
  }

  // ---- the menu ----

  /** Does what `waysOf` lists. */
  goWay({ way }) {
    if (way === "pull") this.start({ do: "pull" }, "Pulling");
    else this.start({ do: way === "publish" ? "push" : way });
  }

  openMenu() {
    const { state } = this;
    if (!state) return toast("This folder is not in a Git repository", "info");
    const section = headOf(state);
    const ways = waysOf(state, this.pullFirst).map((one) => ({ id: one.way, label: WAYS[one.way].label, detail: one.tip, section, on: () => this.goWay(one) }));
    const others = state.unpushed === null && state.branch && state.head && !state.doing ? state.remotes.filter((remote) => remote !== state.target?.split("/")[0]) : [];
    this.items = [
      ...(state.doing ? [this.abortItem(state, section)] : []),
      ...ways,
      ...others.map((remote) => ({ id: `publish:${remote}`, label: `Publish to ${remote}`, section, on: () => this.start({ do: "push", remote }) })),
      { id: "terminal", label: "Open a terminal", detail: "For anything else", section, disabled: !sessionHere(store.getState()), on: () => this.terminal(state.root) },
    ];
    if (state.remotes.length === 0) this.items.unshift({ id: "none", label: "No remote", detail: "Add one in a terminal: git remote add origin <address>", section, disabled: true, on() {} });
    offer(this.menu, this.items);
  }

  abortItem({ doing }, section) {
    const ours = doing === "merge" || doing === "rebase";
    return { id: "abort", label: ours ? `Abort the ${doing}` : `A ${doing} is not finished`, detail: ours ? "Back to before it" : "Finish it in a terminal", section, disabled: !ours, on: () => this.askAbort() };
  }

  askAbort() {
    const { doing } = this.state ?? {};
    this.ask({ request: { do: "abort" }, title: `Abort the ${doing}?`, message: `Everything goes back to before the ${doing}. What was done to settle its conflicts is lost.`, label: `Abort the ${doing}`, danger: true });
  }

  terminal(cwd) {
    const { desk } = store.getState();
    void this.ide.send({ type: "new_shell_tab", session: desk.current_session, cwd });
  }

  // ---- branches ----

  switchTo(branch) {
    this.start({ do: "switch", branch: branch.name }, `Switching to ${branch.name}`);
  }

  /** One of the other side's gets a branch of its own here, which follows it. */
  switchToRemote(branch) {
    this.start({ do: "create", name: localName(branch.name), from: branch.name, follows: true }, `Switching to ${branch.name}`);
  }

  startNew(branches) {
    const { state } = this;
    if (!state) return;
    const starts = branches.filter((one) => !one.here).slice(0, STARTS_MAX).map((one) => one.name);
    this.from.set_options([{ value: HERE, label: `Start here (${headOf(state)})` }, ...starts.map((name) => ({ value: `from:${name}`, label: `Start at ${name}` }))]);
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
    if (!name || !this.state) return;
    const checking = this.look({ type: "git_name", root: this.state.root, name });
    this.checking = checking;
    const said = await checking.next();
    if (this.checking !== checking) return;
    this.checking = null;
    this.problem = said?.problem ?? "";
    this.cx.notify();
  }

  create() {
    const name = this.name.value().trim();
    if (!name || this.problem || this.checking) return;
    const from = this.from.value();
    this.naming.commit();
    // (from here every file stays as it is)
    if (from === HERE) this.start({ do: "create", name });
    else this.start({ do: "create", name, from: from.slice("from:".length) }, `Switching to ${name}`);
  }

  offerMerged(merged) {
    const section = `All in ${headOf(this.state ?? { branch: "", head: "" })}`;
    this.gone = merged.map((one) => ({ id: one.name, label: one.name, detail: one.subject, section, on: () => this.start({ do: "delete", branch: one.name }) }));
    // once the menu this was chosen in is gone
    void Promise.resolve().then(() => offer(this.goners, this.gone));
  }

  // ---- drawing ----

  /** Beside the branch: how far it is from the other side, and the next step. @returns {any[]} */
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
    const [next] = waysOf(state, this.pullFirst);
    const far = distance(state, next?.way);
    const more = IconButton.new("git-more", "ellipsis", "Fetch, pull or push").size("sm").variant("ghost").on_click(() => this.openMenu());
    return [
      ...(far ? [Text.new(far).size("xs").ink("muted").mono().flex_none()] : []),
      ...(next ? [this.step(next)] : []),
      more,
    ];
  }

  step(next) {
    const { icon, label } = WAYS[next.way];
    const go = () => this.goWay(next);
    if (next.way === "fetch") return IconButton.new("git-next", icon, `Fetch: ${next.tip[0].toLowerCase()}${next.tip.slice(1)}`).size("sm").variant("ghost").on_click(go);
    return Button.new("git-next").label(next.count > 0 ? `${label} ${next.count}` : label).icon(icon).tooltip(next.tip).size("sm").variant("secondary").on_click(go);
  }

  /** Under the title while git is in the middle of something. @returns {any[]} */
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
        .when(doing === "merge" || doing === "rebase", (row) => row.child(Button.new("git-abort").label("Abort").size("sm").variant("ghost").disabled(this.busy() !== null).on_click(() => this.askAbort()))),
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
        .on_confirm(() => void (asked && this.go(asked.request))),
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
        this.start({ do: "join", how }, how === "merge" ? "Merging" : "Rebasing");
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
    const signs = kind === "sign_in";
    const here = sessionHere(store.getState());
    return form(signs ? "Git needs to sign in" : title, signs ? "The other side wants a password or a key that git does not have here. Sign in once in a terminal: git keeps it for the next time." : said.includes(why) ? "Git says:" : why)
      .when(said !== "", (it) => it.child(list(said.split("\n"))))
      .submit_label(here ? "Open a terminal" : "Close")
      .on_submit(() => (close(), here && this.terminal(state.root)));
  }
}
