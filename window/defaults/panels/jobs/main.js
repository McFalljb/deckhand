// Jobs: every job of this Mac and of the machines it is linked to, what each run did, and the form
// that writes a job. It is over the work area while `ui.jobs_open` is set, the core's focus is on Jobs, or
// its left column is Jobs' (the sidebar and the menus open it that way).

import { Background, View, div } from "gpui-kit";
import {
  Badge, Button, Card, ConfirmModal, DataTable, Divider, EmptyState, FormModal, HeaderBar, Icon, IconButton, InputState, KeyValueRow, ListDetailShell, OverlayState, Row, ScrollArea, SearchInput, Section, SegmentedControl, Select, SelectState,
  Stack, StatusPill, Switch, TableState, Tabs, Text, Tooltip, WorkspacePage,
} from "deckhand-ui";
import { setUi, store, toast, watch } from "deckhand";
import { ask, unlisted } from "./ask.js";
import { STEP_ICONS, STEP_INK, columns, preview } from "./editor.js";
import { JobForm } from "./form.js";
import { titleSpace, watchTitle } from "../sidebar/title.js";
import { readNote } from "./note.js";
import { STEPS_MAX, TITLES } from "./steps.js";
import { ACTIVITIES, SCOPES, alone, count, duration, firstLine, keyOf, machines, moment, needsYou, owner, plural, result, schedule, sentence, status, unnamed } from "./words.js";

const TABS = ["Overview", "Runs"];
/** How many of the last runs are asked for, and how many once more of them are wanted. */
const [RUNS_FIRST, RUNS_MOST] = [20, 50];
const PAUSING = "No new run starts, and no later step of a run that goes on.";
const EMPTY = /** @type {Record<string, any>} */ (Object.freeze({}));

const LEFT = ["jobs", "all_jobs"];
/** The core's focuses that Atlas answers, its chat too. */
const ATLAS = ["atlas", "services"];

export const isOpen = (s) => s.ui.jobs_open === true || s.navigation.focus_widget === "jobs" || LEFT.includes(s.navigation.left_tab);

/** What is under the page hears nothing of the mouse. */
const page = (content) => {
  const keep = (_, cx) => cx.stop_propagation();
  return div().size_full().on_mouse_down("left", keep).on_mouse_down("right", keep).on_scroll_wheel(keep).child(content);
};

/** The sessions a run opened or handed its items to, each once. */
export function sessionsOf(run) {
  const found = [...(run.meta?.opened ?? []).filter((one) => one.kind === "session"), ...(run.meta?.handoff ?? []).map((one) => ({ ...one, id: one.session, cwd: one.folder, title: one.key }))];
  return found.filter((one, i) => (one.id || one.pi_session_id) && found.findIndex((other) => (one.id ? other.id === one.id : other.pi_session_id === one.pi_session_id)) === i);
}

export default class Jobs extends View {
  init(_, cx) {
    this.titleHere = watchTitle();
    this.cx = cx;
    // it is always there: closed, nothing of the store draws it
    const shown = (read) => (s) => (isOpen(s) ? read(s) : null);
    this.shown = watch((s) => isOpen(s) && (s.navigation.left_tab || "jobs")); // (drawn again for another one: `follow` chose whose jobs)
    this.jobs = watch(shown((s) => s.jobs));
    this.workspaces = watch(shown((s) => s.workspaces));
    this.sessions = watch(shown((s) => s.sessions.open));

    this.mainless = watch(shown((s) => s.settings.items?.find((one) => one.id === "main_folder")?.value === ""));

    this.search = InputState.new("Search jobs, owners, folders");
    this.search.on("change", (_, cx) => cx.notify());
    this.given = ""; // the scope it opened with, which the user may have changed
    this.scope = SelectState.new(SCOPES.map(([id]) => id), SCOPES.map(([, label]) => label), "all");
    this.activity = 0;
    this.folded = new Set();
    this.chosen = "";
    this.areaWidth = Infinity;
    this.areaHeight = 0;
    this.showDetail = false;
    this.tab = 0;

    this.table = TableState.new(["When", "Result", "Duration", "Turns", "Tokens", "Cost", "Exit", "Summary"], [112, 104, 84, 60, 72, 68, 52, 300], ["Duration", "Turns", "Tokens", "Cost", "Exit"]);
    this.table.set_empty("No runs yet");
    this.runs = []; // of the job `runsFor`, newest first
    this.runsFor = "";
    this.runsAsked = ""; // what was asked for last: an answer to anything before it is old
    this.more = ""; // the job that all of its runs are wanted of
    this.run = ""; // the one that is read, of the job `runJob`
    this.runJob = "";
    this.report = null;
    this.reading = 0; // of the runs that were opened, the last one

    this.note = null; // the steps of the job `noteOf`, as its note has them
    this.noteOf = "";
    this.noteAsked = "";
    this.saves = 0; // how often a job was: its steps can be others then

    this.form = new JobForm(
      cx,
      (id, cx) => (this.saves++, this.pick(cx, `0:${id}`)),
      (cx) => this.letGo(cx),
      () => {
        this.leaving = null;
        if (this.discard.is_open()) this.discard.dismiss(); // there is nothing left to ask about
      },
      () => { this.tab = 0; },
    );
    this.discard = OverlayState.new("modal");
    this.leaving = null; // what waits for the answer to it
    this.reassign = OverlayState.new("modal");
    this.newOwner = SelectState.new(["none"], ["Standalone"], "none");
    this.reassigned = null;

    this.asked = false;
    this.wantsNew = false;
    this.sheet = /** @type {any} */ (null); // what the core asked of the form, until it is done: `ui.job_sheet`
    this.cancelling = false; // dismissed while an optimistic set_left_tab("all_jobs") is still in flight
    this.was = null; // what `follow` read last
    const followOf = ({ navigation: at, atlas, ui, sessions }) => [at.focus_widget, at.focus_target, at.left_tab, atlas.open, ui.atlas_open, ui.jobs_open, ui.mods_open, sessions.current ?? 0].join(" ");
    let followKey = followOf(store.getState());
    this.follow();
    const asked = (s) => /** @type {any} */ (s.ui.job_sheet);
    let sheet = asked(store.getState())?.n; // (one from before a reload was answered)
    watch((s) => {
      const wanted = asked(s);
      if (wanted && wanted.n !== sheet) this.sheet = wanted;
      return (sheet = wanted?.n);
    });
    watch((s) => {
      const next = followOf(s);
      if (next !== followKey) {
        followKey = next;
        this.follow();
      }
      return isOpen(s) && !this.cancelling ? (this.wantsNew ? "new" : "open") : "";
    });
  }

  set(cx, fields) {
    Object.assign(this, fields);
    cx.notify();
  }

  // ---- what is shown ----

  wanted() {
    return { query: this.search.value(), scope: this.scope.value() ?? "all", activity: ACTIVITIES[this.activity], project: store.getState().status.session_project };
  }

  listed() {
    return machines(store.getState().jobs, store.getState().workspaces, this.wanted());
  }

  /** The chosen job while the filters leave it, else the first of the list. */
  current(listed = this.listed()) {
    const jobs = listed.flatMap((one) => one.jobs);
    return jobs.find((job) => keyOf(job) === this.chosen) ?? jobs[0];
  }

  /** This Mac's projects, as the forms offer them: folder, name, id. */
  projects() {
    const local = (store.getState().workspaces.items ?? []).filter((one) => !one.machine && one.group !== "chats" && one.listed !== false && one.cwd);
    return local.map((one) => [one.cwd, one.display || one.label || one.name || one.cwd, one.id]);
  }

  /** Where the window went, and whether the core wants a new job. It hears of that in the middle of a change of the store: what it wants done waits for its end. */
  follow() {
    const state = store.getState();
    if (state.ui.jobs_open === true) this.cancelling = false;
    const { focus_widget: widget, focus_target: target, left_tab: left } = state.navigation;
    if (LEFT.includes(left) && !this.cancelling && state.ui.jobs_pending === true) {
      Promise.resolve().then(() => setUi({ jobs_pending: null }));
    }
    const { was } = this;
    const now = {
      focus: `${widget}:${target ?? ""}`,
      left,
      home: state.atlas.open === true,
      atlas: state.ui.atlas_open === true,
      mods: state.ui.mods_open === true,
      session: state.sessions.current ?? 0,
    };
    this.was = now;
    // the project's own Jobs start with its jobs, All jobs with everyone's (a new job asked for says neither). The
    // chats' are not a project's, and what another machine has is not known here.
    if (left !== was?.left && widget !== "jobs" && LEFT.includes(left)) {
      const here = left === "jobs" && state.workspaces.items?.find((one) => one.id === state.status.session_project && !one.machine);
      const own = here ? (here.group === "chats" ? "chats" : "project") : "";
      if (own || this.scope.value() === this.given) this.scope.set_value(own || "all");
      this.given = own;
    }
    // Atlas, Mods, another left tab, or a session was asked for after this page was: this one is not to come back over it
    const away =
      was &&
      ((now.focus !== was.focus && ATLAS.includes(widget)) ||
        (left !== was.left && !LEFT.includes(left)) ||
        (now.home && !was.home) ||
        (now.atlas && !was.atlas) ||
        (now.mods && !was.mods) ||
        (now.session !== was.session && now.session > 0));
    if (away && state.ui.jobs_open === true) Promise.resolve().then(() => setUi({ jobs_open: false }));
    const asked = widget === "jobs" && target === "new";
    this.wantsNew = asked && (this.wantsNew || !this.asked);
    this.asked = asked;
    if (isOpen(state)) return;
    if (this.form.editing && !this.form.unsaved()) this.form.stop(); // (a draft is there again when the page is)
    this.form.drop();
    this.runsAsked = ""; // they are read again when it opens
    this.noteAsked = "";
  }

  /**
   * What a draw found it needs. It may neither send nor open a form, so a timer does, which is this
   * view's own: an answer to what it asks draws this view.
   */
  arrive() {
    if (!this.wantsNew) return;
    this.wantsNew = false;
    this.cx.timer.after(0, (cx) => {
      if (!isOpen(store.getState())) return;
      this.create(cx);
    });
  }

  /** The core's `job_sheet`: a new job of `owner`, the edit of `job`, or the end of either. The window saw that it can be. */
  answer(cx, { open, job: id, owner }) {
    if (!open) return this.form.overlay.is_open() ? this.form.overlay.close() : this.leave(cx, () => {});
    const job = id && store.getState().jobs.items?.find((one) => one.id === id); // (a broken note has none)
    if (id && !job) return;
    this.leave(cx, (cx) => {
      if (!job) return this.begin(owner);
      this.pick(cx, keyOf(job));
      this.edit(cx, job);
    });
  }

  /** The runs of `job`, while they are what is drawn. */
  wantRuns(job) {
    const limit = this.more === job.id ? RUNS_MOST : RUNS_FIRST;
    const wanted = `${job.id} ${job.last_run ?? ""} ${job.last_at ?? ""} ${limit}`;
    if (wanted === this.runsAsked) return;
    this.runsAsked = wanted;
    const mine = () => this.runsAsked === wanted;
    this.cx.timer.after(0, (cx) => {
      if (!mine()) return;
      ask(
        cx,
        { type: "job_runs", job: job.id, limit },
        ({ runs = [] }) => mine() && this.showRuns(job.id, runs),
        (why) => {
          if (!mine()) return;
          if (this.runsFor !== job.id) this.showRuns(job.id, []);
          toast(`The runs could not be read: ${why}`, "danger");
        },
      );
    });
  }

  /** Read the saved steps for multiline previews or when the core's single prompt is incomplete. */
  wantSteps(job) {
    const wanted = [job.id, job.steps, job.prompt, job.last_run, this.saves].join(" ");
    if (wanted === this.noteAsked) return;
    this.noteAsked = wanted;
    const mine = () => this.noteAsked === wanted;
    const done = (text) => void (mine() && Object.assign(this, { note: readNote(text ?? "").form?.steps ?? null, noteOf: job.id }));
    const no = () => done("");
    this.cx.timer.after(0, (cx) => {
      if (!mine()) return;
      ask(
        cx,
        { type: "job_list" },
        ({ jobs = [] }, cx) => {
          const path = jobs.find((one) => one.id === job.id)?.path;
          if (!path) return done("");
          // what it was opened with can be old by now: the file is what will run
          if (mine()) ask(cx, { type: "doc_open", path }, ({ doc_id }, cx) => mine() && ask(cx, { type: "doc_compare", doc_id, against: "disk" }, ({ text }) => done(text), no), no);
        },
        no,
      );
    });
  }

  showRuns(id, runs) {
    this.runs = runs;
    this.runsFor = id;
    this.table.set_rows(
      runs.map(({ run, meta = EMPTY }) => {
        const took = Math.max(0, (meta.ended ?? 0) - (meta.started ?? 0));
        const at = meta.started || meta.scheduled_at || 0;
        const number = (value, text) => ({ text: value ? text(value) : "–", sort: value ?? 0 });
        return {
          id: run,
          cells: [
            { text: at ? moment(at) : run, sort: at },
            result(meta.status, meta.headline)[1],
            { text: duration(took), sort: took },
            number(meta.turns, String),
            number(meta.tokens, count),
            number(meta.cost, (cost) => `$${cost.toFixed(2)}`),
            { text: String(meta.exit ?? "–"), sort: meta.exit ?? -1 },
            meta.headline ?? "",
          ],
        };
      }),
    );
  }

  // ---- what it does ----

  close() {
    const state = store.getState();
    const { navigation } = state;
    const pending = state.ui.jobs_pending === true;
    const onJobs = LEFT.includes(navigation.left_tab);
    setUi({ jobs_open: false, ...(pending ? { jobs_pending: null } : {}) });
    if (navigation.focus_widget === "jobs") ask(this.cx, { type: "set_focus", widget: "" });
    if (onJobs || pending) {
      if (pending && !onJobs) this.cancelling = true;
      ask(this.cx, { type: "set_left_tab", tab: "sessions", keep_layout: true }, () => (this.cancelling = false), () => (this.cancelling = false));
    }
  }

  /** The core keeps the focus it gave: until it is let go, asking for a new job again changes nothing. */
  letGo(cx) {
    const { focus_widget: widget, focus_target: target } = store.getState().navigation;
    if (widget === "jobs" && target === "new") ask(cx, { type: "set_focus", widget: "" });
  }

  /** Does `go`, which ends the edit of a job: with a draft in it or a save on its way, once the user gave that up. */
  leave(cx, go) {
    if (this.form.unsaved()) {
      this.leaving = go;
      this.discard.open();
    } else {
      this.form.stop();
      go(cx);
    }
    cx.notify();
  }

  /** Whether no job can be kept. A released core does not say it: then by the main folder. */
  homeless() {
    return this.jobs.value?.no_folder ?? this.mainless.value;
  }

  create(cx) {
    if (this.homeless()) return ask(cx, { type: "setup_sheet", open: true }); // it could not be kept
    this.leave(cx, () => this.begin());
  }

  begin(owner = "") {
    const { workspaces, status: desk } = store.getState();
    const here = (workspaces.items ?? []).find((one) => one.id === desk.session_project);
    this.form.create(this.projects(), owner || here?.cwd);
  }

  choose(cx, key) {
    if (key !== this.form.editing) this.leave(cx, (cx) => this.pick(cx, key));
  }

  pick(cx, key) {
    Object.assign(this, { chosen: key, tab: 0, showDetail: true });
    this.read("");
    cx.notify();
  }

  /** Shows `run` of the job `id`, "" for none of them. Another job can have a run of the same name: what this gives back is which reading it is. */
  read(run, id = "") {
    Object.assign(this, { run, runJob: id, report: null });
    return ++this.reading;
  }

  /** Reads what a run said, and marks it read. */
  open(cx, job, run) {
    const turn = this.read(run, job.id);
    this.showTab(1, cx);
    const mine = (report) => turn === this.reading && (this.report = report);
    ask(cx, unlisted({ type: "job_run_report", job: job.id, run }), mine, (error) => mine({ error }));
    ask(cx, { type: "job_mark_read", job: job.id, run });
  }

  followUp(cx, job, run) {
    ask(cx, unlisted({ type: "job_follow_up", job: job.id, ...(run ? { run } : {}) }), (_, cx) => {
      this.close();
      ask(cx, { type: "set_focus", widget: "atlas:chat" }); // the core wrote it into Atlas's chat, not on its page
    });
  }

  /**
   * Where a run's session is now: open, in the history of a project, or nowhere.
   * @returns {import("deckhand").Command | null}
   */
  way({ id, pi_session_id, cwd }) {
    const open = (this.sessions.value ?? []).find((one) => (id && one.id === id) || (pi_session_id && one.pi_session_id === pi_session_id));
    if (open) return { type: "focus_session", session: open.id };
    const project = this.projects().find(([folder]) => folder === cwd);
    return pi_session_id && project ? { type: "open_session", project_id: project[2], pi_session_id } : null;
  }

  /** Opens a note that no id leads to: the one at the same place of the core's list, which has the paths. */
  openNote(cx, job) {
    ask(cx, { type: "job_list" }, ({ jobs = [] }, cx) => {
      const twins = jobs.filter((one) => one.id === job.id);
      const found = twins.length === job.twins ? twins[job.nth] : null;
      if (!found?.path || found.name !== job.name) return toast("The notes changed meanwhile. Choose the job again.", "danger");
      ask(cx, { type: "open_file", path: found.path }, () => this.close());
    });
  }

  askOwner(cx, job) {
    const owners = [["none", "Standalone"], ["atlas", "Atlas"], ["chats", "Chats"], ...this.projects().map(([, name, id]) => [String(id), name])];
    this.newOwner.set_options(owners.map(([value, label]) => ({ value, label })));
    this.newOwner.set_value(job.owner_kind === "project" ? String(job.owner_project) : ["atlas", "chats"].includes(job.owner_kind) ? job.owner_kind : "none");
    this.reassigned = { ...job }; // of this question alone: the answer to an earlier one does not close it
    this.reassign.open();
    cx.notify();
  }

  // ---- drawing ----

  get compact() {
    return this.areaWidth < 600;
  }

  get wide() {
    // Leave a readable workflow even at the list divider's widest setting.
    return Number.isFinite(this.areaWidth) && this.areaWidth >= 1300;
  }

  render() {
    const { sheet } = this;
    if (sheet) {
      this.sheet = null;
      this.cx.timer.after(0, (cx) => this.answer(cx, sheet)); // (as in `arrive`; a draft may wait with the page closed)
    }
    if (!this.shown.value || this.cancelling) {
      // a form that is open holds a draft: it is finished first, over whatever came in the page's place
      const drafts = this.form.overlay.is_open() || this.reassign.is_open() || this.discard.is_open();
      return drafts ? div().child(this.form.render()).child(this.ownerForm()).child(this.question()) : div().hidden();
    }
    this.arrive();
    const jobs = this.jobs.value;
    const all = [...(jobs.items ?? []), ...(jobs.remote ?? [])];
    return page(
      Stack.new()
        .size_full()
        .spacing("none")
        .child(
          WorkspacePage.new("jobs-page", ["Jobs"]).top_bar(this.header(jobs))
            .child(!all.length && !this.form.editing ? this.first() : this.list()),
        )
        .when(this.form.overlay.is_open(), (el) => el.child(this.form.render()))
        .when(this.reassign.is_open(), (el) => el.child(this.ownerForm()))
        .when(this.discard.is_open(), (el) => el.child(this.question())),
    ).id("jobs-area").on_size_change(({ width, height }, cx) => {
      // Measure the work area, not the whole window: the Bridge can take most of a small window.
      if (width !== this.areaWidth || height !== this.areaHeight) this.set(cx, { areaWidth: width, areaHeight: height });
    });
  }

  closeButton() {
    return IconButton.new("jobs-close", "close", "Close Jobs").on_click((_, cx) => this.leave(cx, () => this.close()));
  }

  header(jobs) {
    const { primary, surface } = this.cx.theme().colors;
    const header = HeaderBar.new().when(!!this.titleHere.value, (el) => el.child(titleSpace(this.titleHere.value)));
    if (this.compact && (this.form.editing || (this.showDetail && this.chosen && keyOf(this.current() ?? {}) === this.chosen))) {
      return header.child(Row.new().flex_1().inset("md", "xs").justify("between")
        .child(Button.new("jobs-back").icon("arrow-left").label("Back to jobs").variant("ghost").on_click((_, cx) => this.leave(cx, (cx) => this.set(cx, { showDetail: false }))))
        .when(jobs.paused, (el) => el.child(StatusPill.new("warning", "All jobs paused")))
        .child(this.closeButton()));
    }
    const summary = Row.new().spacing("sm").flex_wrap()
      .child(Icon.new("calendar").ink("warning"))
      .child(Text.new("Jobs").size("lg").weight("semibold"))
      .when(jobs.unread, (el) => el.child(Badge.new(`${jobs.unread} unread`).tone("accent")))
      .child(jobs.paused ? StatusPill.new("warning", "All jobs paused") : StatusPill.new("success", "Schedules on"))
      .when(jobs.limit_reached, (el) => el.child(StatusPill.new("danger", "Spending limit reached")))
      .when(jobs.other_machines, (el) => el.child(Text.new(`${jobs.other_machines} on other machines`).size("sm").ink("muted")));
    const actions = Row.new().spacing("xs").flex_wrap()
      .when(jobs.items?.some((job) => job.running), (el) => el.child(Button.new("jobs-stop").label("Stop all runs").icon("square").variant("ghost").on_click((_, cx) => ask(cx, { type: "job_stop" }))))
      .child(jobs.paused
        ? Button.new("jobs-resume").label("Resume all").icon("play").on_click((_, cx) => ask(cx, { type: "jobs_resume" }))
        : Button.new("jobs-pause").label("Pause all").icon("pause").tooltip(PAUSING).variant("ghost").on_click((_, cx) => ask(cx, { type: "jobs_pause" })))
      .when(!this.homeless(), (el) => el.child(Button.new("jobs-new").label("New job").icon("plus").variant("primary").on_click((_, cx) => this.create(cx))));
    return header.child(
      Row.new().flex_1().min_w_0().inset("lg", "sm").spacing("sm").bg(Background.linear_gradient(110, primary, surface).opacity(0.1))
        .child(Row.new().flex_1().min_w_0().flex_wrap().justify("between").spacing("sm").child(summary).child(actions))
        .child(this.closeButton().flex_none()),
    );
  }

  first() {
    const how = (icon, ink, title, text) => Card.new().flex_1().flex_basis(176).min_w_0().spacing("xs").child(Row.new().spacing("sm").child(Icon.new(icon).ink(ink)).child(Text.new(title).weight("medium"))).child(Text.new(text).size("sm").ink("muted").wrap());
    return Stack.new()
      .size_full()
      .align("center")
      .justify("center")
      .spacing("lg")
      .inset("xl")
      .child(
        div()
          .h(200)
          .child(
            this.homeless()
              ? EmptyState.new("Jobs need a main folder")
                  .icon("folder")
                  .description("Choose a main folder in setup. Deckhand saves each job there as a note.")
                  .action(Button.new("jobs-setup").label("Set up Deckhand…").variant("primary").on_click((_, cx) => this.create(cx)))
              : EmptyState.new("No jobs yet")
                  .icon("calendar")
                  .description("Run a pi prompt on demand or on a schedule. Each job runs in its owner’s folder on this Mac.")
                  .action(Button.new("jobs-first").label("New job").variant("primary").on_click((_, cx) => this.create(cx))),
          ),
      )
      .when(!this.compact, (el) => el.child(
        Row.new()
          .align("stretch")
          .flex_wrap()
          .spacing("md")
          .w_full()
          .max_w(760)
          .child(how("calendar", "warning", "Schedule", "Run once, set an interval or choose a time of day."))
          .child(how("folder", "info", "Workspace", "Choose a folder and set access and spending limits."))
          .child(how("bell", "accent", "Reports", "Review past runs and see which ones need your attention.")),
      ));
  }

  list() {
    const listed = this.listed();
    const shown = listed.flatMap((one) => one.jobs);
    // A filter or a refresh can remove the selected row. Never replace a draft with the next match.
    const editing = this.form.editing;
    const current = editing ? shown.find((job) => keyOf(job) === editing) : this.current(listed);
    const filtered = this.search.value() !== "" || this.scope.value() !== "all" || this.activity > 0;
    const detail = () => editing ? this.editor(editing) : current.machine ? this.remote(current, listed) : unnamed(current) ? this.broken(current) : this.detail(current);
    if (this.compact && (editing || (this.showDetail && current && keyOf(current) === this.chosen))) {
      return detail();
    }
    const several = listed.length > 1;
    const rows = listed.flatMap((machine) => {
      const folded = several && this.folded.has(machine.no);
      const head = Row.new()
        .spacing("xs")
        .inset("sm", "xs")
        .label(`${folded ? "Show" : "Hide"} the jobs on ${machine.name}`)
        .on_click((_, cx) => (this.folded.has(machine.no) ? this.folded.delete(machine.no) : this.folded.add(machine.no), cx.notify()))
        .child(Icon.new(folded ? "chevron-right" : "chevron-down").size("sm").ink("muted"))
        .child(Tooltip.new(machine.name).flex_1().min_w_0().child(Text.new(machine.name).size("sm").weight("medium").ink("secondary")))
        .child(Text.new(String(machine.jobs.length)).size("sm").ink("muted"));
      return [...(several ? [head] : []), ...(folded ? [] : machine.jobs.map((job) => this.row(job, current && keyOf(job) === keyOf(current))))];
    });
    const filters = [
      SegmentedControl.new("jobs-activity", ACTIVITIES).index(this.activity).on_select((activity, cx) => this.set(cx, { activity })),
      Select.new(this.scope).label("Owner").size("sm").on_change((_, cx) => cx.notify()),
      ...(filtered ? [Button.new("jobs-clear").label("Clear filters").size("sm").variant("ghost").on_click((_, cx) => this.clear(cx))] : []),
    ];
    if (this.compact) {
      return Stack.new().size_full()
        .child(Stack.new().flex_none().spacing("sm").inset("md")
          .child(SearchInput.new(this.search).label("Search jobs").clearable())
          .child(Row.new().flex_wrap().spacing("xs").children(filters)))
        .child(Divider.new())
        .child(rows.length ? ScrollArea.new("jobs-list").child(Stack.new().inset("xs").spacing("xxs").children(rows)) : EmptyState.new("No jobs match").description("Clear the filters to see every job."));
    }
    const shell = ListDetailShell.new("jobs-list", "All jobs", this.search).count(shown.length).list_width(300, 296, Math.min(420, this.areaWidth - 300))
      .empty_list("No jobs match", "Clear the filters to see every job.")
      .empty_detail("No job selected", "Choose one to see its runs.")
      .when(editing || current, (el) => el.detail(detail()));
    for (const filter of filters) shell.filter(filter);
    for (const row of rows) shell.row(row);
    return shell;
  }

  /** Keep the original job's run context even when a filter hides its row. */
  editor(key) {
    const asNote = (cx) => ask(cx, { type: "job_open", job: key.slice(2), what: "note" }, () => this.close());
    const matches = (this.jobs.value.items ?? []).filter((job) => keyOf(job) === key);
    const job = matches.length === 1 && !unnamed(matches[0]) ? matches[0] : null;
    const runs = job && this.tab === 1;
    const context = job && Row.new().flex_none().inset("md", "xs").spacing("sm").flex_wrap().justify("between")
      .child(this.tabs())
      .child(Row.new().spacing("xs").flex_wrap()
        .child(StatusPill.new(...status(job)))
        .when(job.last_at, (el) => el.child(Text.new(`Last run ${moment(job.last_at)}`).size("xs").ink("muted"))));
    return this.form.inline((cx) => this.leave(cx, () => {}), (cx) => this.leave(cx, asNote), {
      context, compact: this.compact,
      side: job && !runs && this.wide ? this.side(job, this.form) : null,
      history: runs && ScrollArea.new("job-form-runs").child(Stack.new().inset("md").child(this.history(job))),
    });
  }

  showTab(tab, cx) {
    // The field that held the keyboard may leave the tree when a tab changes.
    if (this.form.editing && tab !== this.tab) this.form.keys.focus();
    this.set(cx, { tab });
  }

  tabs() {
    return Tabs.new("job-tabs", TABS).index(this.tab).on_select((tab, cx) => this.showTab(tab, cx));
  }

  question() {
    const name = this.form.name.value().trim();
    const lost = this.form.sending ? "This job is still being saved. The save may finish, but later edits will be lost." : `You’ll lose your changes to ${name ? `“${name}”` : "this job"}.`;
    return ConfirmModal.new(this.discard, "Discard unsaved changes?", lost)
      .confirm_label("Discard changes")
      .cancel_label("Keep editing")
      .danger()
      .on_confirm((cx) => {
        const go = this.leaving;
        this.leaving = null;
        this.form.stop();
        go?.(cx);
        cx.notify();
      })
      .on_close((done, cx) => {
        if (!done) {
          this.leaving = null;
          this.letGo(cx);
        }
        cx.notify();
      });
  }

  clear(cx) {
    this.search.set_value("");
    this.scope.set_value("all");
    this.activity = 0;
    cx.notify();
  }

  row(job, selected) {
    const [tone, word] = status(job);
    return Row.new()
      .spacing("sm")
      .inset("sm")
      .label(`${job.name}, ${word}`)
      .selected(selected)
      .on_click((_, cx) => this.choose(cx, keyOf(job)))
      .child(
        Stack.new()
          .spacing("xxs")
          .flex_1()
          .min_w_0()
          .child(Tooltip.new(job.name).min_w_0().child(Text.new(job.name).weight(selected ? "semibold" : "medium")))
          .child(Row.new().spacing("xs")
            .child(Text.new([job.paused ? "Paused" : job.enabled ? job.schedule_text || job.schedule : "Off", owner(job)].filter(Boolean).join(" · ")).size("xs").ink("muted").flex_1().min_w_0())
            .when(job.unread, (el) => el.child(Badge.new(String(job.unread)).tone("accent")))
            .child(StatusPill.new(tone, word))),
      );
  }

  /** The user's part of a job's last run. */
  needs(job, ...actions) {
    const lines = (job.needs_you ?? []).length > 0 ? job.needs_you : [job.last_headline].filter(Boolean);
    return Card.new()
      .child(Row.new().spacing("sm").child(Icon.new("circle-alert").ink("warning")).child(Text.new("Needs you").weight("semibold")))
      .children(lines.map((line) => Text.new(`• ${line}`).wrap()))
      .when(actions.length > 0, (el) => el.child(Row.new().spacing("sm").flex_wrap().children(actions)));
  }

  heading(job, ...actions) {
    const about = [job.schedule_text || job.schedule, owner(job), job.folder].filter(Boolean).join(" · ");
    return Row.new()
      .align("center")
      .justify("between")
      .spacing("md")
      .flex_wrap()
      .child(
        Stack.new()
          .spacing("xxs")
          .min_w_0()
          .child(Row.new().spacing("sm").flex_wrap().child(Text.new(job.name).size("lg").weight("semibold").wrap()).child(StatusPill.new(...status(job))).when(job.paused, (el) => el.child(StatusPill.new(...schedule(job)))))
          .child(Text.new(about).size("sm").ink("muted").wrap()),
      )
      .when(actions.length, (el) => el.child(Row.new().spacing("xs").flex_wrap().children(actions)));
  }

  /** A job of another machine: its id says nothing here, so there is nothing to press. */
  remote(job, listed) {
    return ScrollArea.new("jobs-remote").child(
      Stack.new()
        .spacing("lg")
        .inset("lg")
        .child(this.heading(job))
        .child(Text.new(`On ${listed.find((one) => one.no === job.machine).name}. Change it there: this Mac only shows it.`).ink("muted").wrap())
        .when(needsYou(job), (el) => el.child(this.needs(job)))
        .child(Card.new().child(KeyValueRow.new("Last run", job.last_headline || sentence(job.last_status) || "Not run yet"))),
    );
  }

  /** A job that a command would miss, or take another one for: there is only its note to open, and its run to stop when its id is its own. */
  broken(job) {
    const bar = [
      ...(job.running && alone(job) ? [this.stopRun(job)] : []),
      Button.new("job-fix").label("Open its note").icon("file-text").variant("primary").on_click((_, cx) => this.openNote(cx, job)),
    ];
    return ScrollArea.new("jobs-broken").child(
      Stack.new()
        .spacing("lg")
        .inset("lg")
        .child(this.heading(job, ...bar))
        .child(Text.new(unnamed(job)).ink("warning").wrap())
        .when(job.error, (el) => el.child(Text.new(job.error).ink("danger").wrap())),
    );
  }

  stopRun(job) {
    return Button.new("job-stop").label("Stop run").icon("square").variant("danger").on_click((_, cx) => ask(cx, { type: "job_stop", job: job.id }));
  }

  edit(cx, job, /** @type {number | "settings" | "add"} */ step = 0) {
    this.chosen = keyOf(job);
    this.showDetail = true;
    this.form.edit(cx, job, this.projects(), step);
  }

  detail(job) {
    const press = (id, icon, label, request) => IconButton.new(id, icon, label).on_click((_, cx) => ask(cx, request));
    const paused = this.jobs.value.paused === true;
    const bar = [
      job.running
        ? this.stopRun(job)
        : Button.new("job-run")
            .label("Run now")
            .icon("play")
            .variant("primary")
            .disabled(paused)
            .tooltip(paused ? "All jobs are paused. Resume them first." : "Run it at once")
            .on_click((_, cx) => ask(cx, { type: "job_run_now", job: job.id })),
      Button.new("job-edit").label("Edit").icon("pencil").tooltip("Edit this job’s name and steps").on_click((_, cx) => this.edit(cx, job)),
      job.paused ? press("job-resume", "play", "Resume this job", { type: "jobs_resume", job: job.id }) : press("job-pause", "pause", `Pause this job. ${PAUSING}`, { type: "jobs_pause", job: job.id }),
      IconButton.new("job-note", "file-text", "Edit as note").on_click((_, cx) => ask(cx, { type: "job_open", job: job.id, what: "note" }, () => this.close())),
      IconButton.new("job-owner", "folder-input", "Change owner").on_click((_, cx) => this.askOwner(cx, job)),
      // the core asks first, and the window shows its question
      press("job-delete", "trash", job.running ? "Stop the run before deleting this job" : "Delete: its note goes to the Trash", { type: "job_delete", job: job.id }).disabled(!!job.running),
    ];
    const notices = Stack.new().spacing("sm")
        .when(this.tab === 0 && needsYou(job), (el) =>
          el.child(
            this.needs(
              job,
              Button.new("job-ask").label("Ask Atlas").variant("primary").on_click((_, cx) => this.followUp(cx, job)),
              ...(job.last_run ? [Button.new("job-last").label("View output").on_click((_, cx) => this.open(cx, job, job.last_run))] : []),
              Button.new("job-handled").label("Mark handled").variant("ghost").on_click((_, cx) => ask(cx, unlisted({ type: "job_mark_read", job: job.id, dismiss: true }))),
            ),
          ),
        )
        .when(job.progress, (el) => el.child(Text.new(job.progress).ink("accent").wrap()))
        .when(job.paused_why, (el) => el.child(Text.new(job.paused_why).ink("warning").wrap()))
        .children((job.warnings ?? []).map((line) => Text.new(line).ink("warning").wrap()));
    const header = Stack.new().flex_none().spacing("md").inset("md").child(this.heading(job, ...bar)).child(this.tabs());
    const content = Stack.new().inset("lg", "sm").spacing("sm").child(notices);
    if (this.wide && this.tab === 0) {
      const steps = ScrollArea.new(`job-steps-${job.id}`).child(content.child(this.steps(job)));
      return Stack.new().size_full().child(header).child(Divider.new()).child(columns(steps, this.side(job)));
    }
    return ScrollArea.new(`jobs-detail-${job.id}`).child(Stack.new().child(header).child(content.child(this.tab === 0 ? this.overview(job) : this.history(job))));
  }

  facts(job, draft = null) {
    const { paused, limits } = this.jobs.value;
    const next = paused ? "All jobs are paused" : job.paused ? "Paused" : !job.enabled ? "Only when you run it" : job.next_text || "Only when you run it";
    const took = (seconds) => (seconds ? duration(seconds).replace(/ 00[sm]$/, "") : "No limit");
    const values = draft ?? job;
    const facts = [
      ["Access", { read: "Read only", full: "Full" }[values.access] ?? values.access],
      ["Notify", { attention: "Needs attention", always: "Always", never: "Never" }[values.notify] ?? values.notify],
      ["Model", job.steps ? values.model || "pi default" : ""],
      ["Max turns", String(values.max_turns || limits?.max_turns || "No limit")],
      ["Timeout", draft ? draft.timeout || took(limits?.timeout) : took(job.timeout || limits?.timeout)],
    ];
    return { next, facts: facts.filter(([, value]) => value) };
  }

  /** A job's saved run history stays in sight while its steps are edited. */
  side(job, form = null) {
    const draft = form?.values();
    const { next, facts } = this.facts(job, draft);
    const belongs = form ? form.ownerName() : owner(job);
    const scheduleLabel = form ? form.when() : job.schedule_text || job.schedule;
    const summary = Card.new().spacing("md")
      .child(Row.new().spacing("sm").justify("between").flex_wrap()
        .child(Button.new("job-settings").label("Schedule & settings").icon("sliders-horizontal").variant("ghost").on_click((_, cx) => form ? form.choose(cx, "") : this.edit(cx, job, "settings")))
        .child(form ? StatusPill.new(form.enabled === "true" ? "success" : "neutral", form.enabled === "true" ? "Enabled" : "Disabled")
          : Switch.new("job-enabled").label("Enabled").checked(!!job.enabled).on_change((on, cx) => ask(cx, { type: "job_set_enabled", job: job.id, on }))))
      .child(Divider.new())
      .child(Row.new().spacing("sm").child(Icon.new("calendar").ink("warning")).child(Text.new(scheduleLabel).weight("semibold").flex_1().min_w_0().wrap()))
      .child(KeyValueRow.new(form?.dirty() ? "Saved next run" : "Next run", next))
      .child(KeyValueRow.new("Owner", belongs))
      .child(KeyValueRow.new("Runs in", (draft ?? job).folder || "Owner’s folder").mono())
      .child(Divider.new())
      .children(facts.map(([name, value]) => KeyValueRow.new(name, value)));
    return {
      id: job.id, summary, runs: this.recent(job),
      width: Math.min(480, Math.max(360, Math.round(this.areaWidth * 0.24))),
      editorHeight: Math.min(580, Math.max(260, Math.round(this.areaHeight * 0.43))),
    };
  }

  recent(job) {
    if (job.last_run || job.running) this.wantRuns(job);
    const rows = this.runsFor === job.id ? this.runs.slice(0, 4) : [];
    return Card.new().spacing("sm")
      .child(Row.new().spacing("sm").child(Icon.new("clock").ink("secondary")).child(Text.new("Recent runs").weight("semibold").flex_1())
        .child(Button.new("job-all-runs").label("View all").size("sm").variant("ghost").on_click((_, cx) => this.showTab(1, cx))))
      .when(job.last_headline, (el) => el.child(Text.new(job.last_headline).size("sm").ink("secondary").wrap()))
      .children(rows.map(({ run, meta = EMPTY }, i) => Row.new().id(`recent-run-${i}`).label(`View output for ${run}`).inset("xs", "sm").spacing("sm").flex_wrap()
        .on_click((_, cx) => this.open(cx, job, run))
        .child(Text.new(meta.started || meta.scheduled_at ? moment(meta.started || meta.scheduled_at) : run).size("sm").flex_1().min_w_0().wrap())
        .child(StatusPill.new(...result(meta.status, meta.headline)))
        .when(meta.ended && meta.started, (el) => el.child(Text.new(duration(meta.ended - meta.started)).size("xs").mono().ink("muted")))
        .child(Icon.new("chevron-right").size("sm").ink("muted"))))
      .when(!rows.length, (el) => el.child(Text.new(job.last_at ? `Last run ${moment(job.last_at)}` : job.running ? "Running now" : "No runs yet").size("sm").ink("muted")))
      .when(job.last_run && !needsYou(job), (el) => el.child(Row.new().child(Button.new("job-last").label("View output").size("sm").on_click((_, cx) => this.open(cx, job, job.last_run)))));
  }

  overview(job) {
    const { next, facts } = this.facts(job);
    const part = (title, ...what) => Stack.new().spacing("xxs").child(Text.new(title).size("sm").ink("muted")).children(what);
    const settings = Card.new().spacing("sm")
      .child(Row.new().justify("between").flex_wrap().spacing("xs")
        .child(Button.new("job-settings").label("Schedule & settings").icon("sliders-horizontal").size("sm").variant("ghost").on_click((_, cx) => this.edit(cx, job, "settings")))
        .child(Switch.new("job-enabled").label("Enabled").checked(!!job.enabled).on_change((on, cx) => ask(cx, { type: "job_set_enabled", job: job.id, on }))))
      .child(Row.new().align("start").spacing("md").flex_wrap()
        .child(part("Next run", Text.new(next).weight("medium").wrap()).flex_1().flex_basis(130).min_w_0())
        .child(part("Last run", Text.new(job.last_at ? moment(job.last_at) : "Not run yet").weight("medium").wrap()).flex_1().flex_basis(130).min_w_0())
        .when(job.last_run && !needsYou(job), (el) => el.child(Button.new("job-last").label("View output").size("sm").on_click((_, cx) => this.open(cx, job, job.last_run)))))
      .when(job.last_headline && !needsYou(job), (el) => el.child(Text.new(job.last_headline).size("sm").ink("secondary").wrap()))
      .child(Divider.new())
      .child(Row.new().align("start").spacing("md").flex_wrap().justify("between").children(facts.map(([name, value]) => part(name, Text.new(value).wrap()))));
    return Stack.new().spacing("md").child(settings).child(this.steps(job));
  }

  /** What it does, from the first step to the last. One is pressed to edit it. */
  steps(job) {
    const full = job.steps > 1 || (job.steps === 1 && this.wide);
    if (full) this.wantSteps(job);
    const waits = full && this.noteOf !== job.id;
    const read = full && !waits ? this.note : null;
    // where they cannot be read or listed there is what the core says of its first prompt
    const steps = waits ? [] : read ?? (job.prompt ? [{ kind: "prompt", name: "", text: job.prompt }] : []);
    return Section.new("Steps")
      .count(job.steps || steps.length)
      .spacing(this.wide ? "lg" : "sm")
      .action(Button.new("job-add-step").label("Add step").icon("plus").size("sm").variant("ghost").disabled(job.steps >= STEPS_MAX).on_click((_, cx) => this.edit(cx, job, "add")))
      .children(
        steps.map(({ kind, name, text }, i) => this.wide
          ? preview(`job-step-${i}`, i, kind, name, text, `Edit step ${i + 1}: ${name || TITLES[kind]}`, (cx) => this.edit(cx, job, read ? i : 0))
          : Row.new()
            .id(`job-step-${i}`)
            .align("start")
            .spacing("sm")
            .inset("sm")
            .label(`Edit step ${i + 1}: ${name || TITLES[kind]}`)
            .on_click((_, cx) => this.edit(cx, job, read ? i : 0))
            .child(Text.new(String(i + 1)).ink("muted").mono())
            .child(
              Stack.new()
                .flex_1()
                .min_w_0()
                .spacing("xxs")
                .child(Row.new().spacing("sm").child(Icon.new(STEP_ICONS[kind]).ink(STEP_INK[kind])).child(Text.new(name ? `${TITLES[kind]} · ${name}` : TITLES[kind]).weight("medium").min_w_0()))
                .child(Text.new(read ? firstLine(text, kind === "script") || "Empty" : text).size("sm").ink("secondary").mono(kind === "script").wrap(!read)),
            )
            .child(Icon.new("chevron-right").size("sm").ink("muted")),
        ),
      )
      .when(waits, (el) => el.child(Text.new("Reading them…").size("sm").ink("muted")))
      .when(job.steps > 1 && !waits && !read, (el) => el.child(Text.new(`It has ${job.steps} steps. This is its first prompt.`).size("sm").ink("muted")));
  }

  history(job) {
    this.wantRuns(job);
    const read = this.runsFor === job.id;
    const going = job.running && (this.jobs.value.runs ?? []).find((run) => run.job_id === job.id);
    return Stack.new()
      .spacing("lg")
      .when(this.run && this.runJob === job.id, (el) => el.child(this.output(job)))
      .when(going, (el) =>
        el.child(
          Card.new()
            .child(Row.new().spacing("sm").flex_wrap().child(StatusPill.new("accent", "Running now")).child(Text.new(`${duration(going.duration)} · ${plural(going.turns ?? 0, "turn")}`).size("sm").ink("muted")))
            .child(Text.new(going.log_tail || "No output yet").size("sm").ink("secondary").mono().wrap()),
        ),
      )
      .child(Row.new().flex_wrap().spacing("sm").child(Text.new("Run history").weight("semibold"))
        .when(read && this.runs.length, (el) => el.child(Text.new("Select a run to see its output.").size("sm").ink("muted").wrap())))
      .child(
        read
          ? div().h(Math.min(360, 48 + Math.max(1, this.runs.length) * 28)).child(DataTable.new(this.table, `Runs of ${job.name}`).density("compact").on_select((run, cx) => this.open(cx, job, run)))
          : Text.new("Reading its runs…").ink("muted"),
      )
      .when(read && this.more !== job.id && this.runs.length >= RUNS_FIRST, (el) =>
        el.child(Row.new().child(Button.new("runs-more").label("Load more").size("sm").variant("ghost").on_click((_, cx) => this.set(cx, { more: job.id })))),
      );
  }

  /** What the chosen run said, and the ways on from it. */
  output(job) {
    const report = this.report;
    const run = (this.runsFor === job.id ? this.runs : []).find((one) => one.run === this.run) ?? { run: this.run };
    const sessions = sessionsOf(run);
    const files = (what) => (_, cx) => ask(cx, { type: "job_open", job: job.id, what }, () => what === "report" && this.close());
    return Card.new()
      .child(
        Row.new()
          .justify("between")
          .spacing("sm")
          .child(
            Row.new()
              .spacing("sm").flex_1().min_w_0().flex_wrap()
              .child(Text.new("Run output").weight("semibold"))
              .child(Text.new(run.run).size("sm").mono().ink("muted").wrap())
              .when(report?.status, (el) => el.child(StatusPill.new(...result(report.status, report.headline))))
              .when(report?.turns, (el) => el.child(Text.new(`${plural(report.turns, "turn")} · $${(report.cost ?? 0).toFixed(2)}`).size("sm").ink("muted"))),
          )
          .child(IconButton.new("run-close", "close", "Hide output").on_click((_, cx) => (this.read(""), cx.notify()))),
      )
      .child(
        Row.new()
          .spacing("sm")
          .flex_wrap()
          .children(
            sessions.map((one, i) => {
              const way = this.way(one);
              const button = Button.new(`run-session-${i}`).label(sessions.length > 1 ? `Go to session ${one.title || i + 1}` : "Go to its session").icon("arrow-right");
              return way ? button.on_click((_, cx) => ask(cx, way, () => this.close())) : button.disabled(true).tooltip("That session is not in Deckhand any more.");
            }),
          )
          .child(Button.new("run-ask").label("Ask Atlas").on_click((_, cx) => this.followUp(cx, job, run.run)))
          // the core opens the files of the last run only
          .when(run.run === job.last_run, (el) =>
            el.child(Button.new("run-report").label("Open report").variant("ghost").on_click(files("report"))).child(Button.new("run-folder").label("Show in Finder").variant("ghost").on_click(files("run_folder"))),
          ),
      )
      .when(run.meta?.steps?.length > 1, (el) => el.child(Row.new().spacing("md").flex_wrap().children(run.meta.steps.map((step, i) => this.went(step, i)))))
      .child(Divider.new())
      .child(report ? Text.new(report.error || report.summary || "This run left no output.").ink(report.error ? "danger" : "primary").wrap() : Text.new("Loading its output…").ink("muted"))
      .when(report?.truncated, (el) => el.child(Text.new("This is the start of a longer report.").size("sm").ink("muted")));
  }

  /** How a step of a run ended, and what it took. */
  went({ kind, name, status, seconds }, i) {
    const [tone, word] = status === "not run" ? /** @type {const} */ (["neutral", "Not run"]) : result(status);
    return Row.new().spacing("xs").flex_wrap().child(Text.new(`${i + 1} ${name || TITLES[kind] || kind}`).size("sm").wrap()).child(StatusPill.new(tone, word)).when(seconds > 0, (el) => el.child(Text.new(duration(seconds)).size("sm").ink("muted")));
  }

  ownerForm() {
    const job = this.reassigned;
    return FormModal.new(this.reassign, "Change owner")
      .description("Changing the owner moves the job to a different list. Its folder and run history stay the same.")
      .submit_label("Change owner")
      .on_submit((cx) => {
        const to = this.newOwner.value() ?? "none";
        ask(cx, { type: "job_owner_reassign", job: job.id, ...(/^\d+$/.test(to) ? { project_id: Number(to) } : { owner: to }) }, () => this.reassigned === job && this.reassign.commit());
      })
      .on_close((_, cx) => cx.notify())
      .when(job, (el) => el.child(Stack.new().spacing("xs")
        .child(Text.new(job.name).weight("semibold").wrap())
        .child(Row.new().spacing("sm").flex_wrap().child(Text.new("Current owner").size("sm").ink("muted")).child(Text.new(owner(job)).size("sm").wrap()))))
      .child(Stack.new().spacing("xs").child(Text.new("New owner").weight("medium")).child(Select.new(this.newOwner).label("Owner").w_full()));
  }
}
