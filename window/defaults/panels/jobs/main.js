// Jobs: every job of this Mac and of the machines it is linked to, what each run did, and the form
// that writes a job. It is over the work area while `ui.jobs_open` is set, the core's focus is on Jobs, or
// its left column is Jobs' (the sidebar and the menus open it that way).

import { View, div } from "gpui-kit";
import {
  Badge, Button, Card, ConfirmModal, DataTable, Divider, EmptyState, FormModal, HeaderBar, Icon, IconButton, InputState, KeyValueRow, ListDetailShell, OverlayState, Row, ScrollArea, SearchInput, Section, SegmentedControl, Select, SelectState,
  Stack, StatusPill, Switch, TableState, Tabs, Text, Tooltip, WorkspacePage,
} from "deckhand-ui";
import { setUi, store, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { about, isOffline, machineOf, may, shows } from "../modals/parts.js";
import { ask, canSend } from "./ask.js";
import { STEP_ICONS, STEP_INK, columns, preview } from "./editor.js";
import { JobForm } from "./form.js";
import { titleSpace, watchTitle } from "../sidebar/title.js";
import { readNote } from "./note.js";
import { STEPS_MAX, TITLES } from "./steps.js";
import { ACTIVITIES, SCOPES, alone, count, duration, firstLine, keyOf, machines, moment, nameOf, needsYou, owner, plural, result, schedule, sentence, status, unnamed } from "./words.js";

/** @typedef {import("../../lib/store.js").DeckhandState} State */
/** @typedef {import("../../lib/store.js").PanelCommandName} PanelCommandName */
/** @template {PanelCommandName} [T=PanelCommandName] @typedef {import("../../lib/store.js").PanelCommand<T>} PanelCommand */
/** @typedef {import("../../lib/protocol.gen.js").JobRow} JobRow */
/** @typedef {import("../../lib/protocol.gen.js").JobOwner} JobOwner */
/** @typedef {import("../../lib/protocol.gen.js").RunRow} RunRow */
/** @typedef {import("../../lib/protocol.gen.js").RunId} RunId */
/** @typedef {import("../../lib/protocol.gen.js").ProjectId} ProjectId */
/** @typedef {import("../../lib/protocol.gen.js").SessionId} SessionId */
/** @typedef {import("../../lib/protocol.gen.js").ConversationId} ConversationId */
/** @typedef {import("../../lib/protocol.gen.js").RunStep} RunStep */
/** @typedef {import("../../lib/protocol.gen.js").JobReportReply} JobReportReply */
/** @typedef {import("../../lib/protocol.gen.js").Exit} Exit */
/** @typedef {import("./words.js").ListedItem} ListedItem */
/** @typedef {import("./steps.js").Step} Step */
/** @typedef {import("gpui-kit").Context | import("gpui-kit").AsyncContext} AnyContext */
/** @typedef {{ open: boolean, job?: string, text?: string, n?: number }} JobSheet */
/** @typedef {{ session?: SessionId, conversation?: ConversationId, project?: ProjectId, folder?: string, title?: string }} RunSession */
/** @typedef {(JobReportReply & { error?: undefined }) | { error: string, run?: undefined, text?: undefined, truncated?: undefined }} LoadedReport */

const TABS = ["Overview", "Runs"];
/** How many of the last runs are asked for, and how many once more of them are wanted. */
const [RUNS_FIRST, RUNS_MOST] = [20, 50];
const PAUSING = "No new run starts, and no later step of a run that goes on.";

const LEFT = ["jobs", "all_jobs"];
/** The core's focuses that Atlas answers, its chat too. */
const ATLAS = ["atlas", "services"];

const read = shows("jobs", "workspaces", "projects", "sessions", "settings", "actions", "desk");
/** @typedef {ReturnType<typeof read>} Read */

const focusOf = (/** @type {State} */ { views }) => views.navigation?.focus ?? "";
const isJobsFocus = (/** @type {string} */ focus) => focus === "jobs" || focus.startsWith("jobs:");

/** @param {State} s */
export const isOpen = (s) => s.ui.jobs_open === true || (!s.ui.jobs_dismissed && (isJobsFocus(focusOf(s)) || LEFT.includes(s.views.desk?.left_tab ?? "")));

/** What is under the page hears nothing of the mouse. */
const page = (content) => {
  const keep = (_, cx) => cx.stop_propagation();
  return div().size_full().on_mouse_down("left", keep).on_mouse_down("right", keep).on_scroll_wheel(keep).child(content);
};

/** The sessions a run opened or handed its items to, each once. @param {RunRow} run @returns {RunSession[]} */
export function sessionsOf(run) {
  /** @type {RunSession[]} */
  const found = [
    ...(run.opened ?? []).map((one) => ({ session: one.session, conversation: one.conversation, project: one.project, folder: one.folder })),
    ...(run.handoff ?? []).map((one) => ({ session: one.session, conversation: one.conversation, folder: one.folder, title: one.key })),
  ];
  return found.filter((one, i) => (one.session || one.conversation) && found.findIndex((other) => (one.session ? other.session === one.session : other.conversation === one.conversation)) === i);
}

/** Formats a protocol `Exit` for display and numeric sorting. @param {Exit | undefined} exit */
function exitCell(exit) {
  if (!exit) return { text: "–", sort: -1 };
  if ("code" in exit) return { text: String(exit.code), sort: exit.code };
  return { text: `sig ${exit.signal}`, sort: 128 + exit.signal };
}

export default class Jobs extends View {
  init(_, cx) {
    this.titleHere = watchTitle();
    this.cx = cx;
    this.search = InputState.new("Search jobs, owners, folders");
    this.search.on("change", (_, cx) => cx.notify());
    this.given = ""; // the scope it opened with, which the user may have changed
    this.scope = SelectState.new(SCOPES.map(([id]) => id), SCOPES.map(([, label]) => label), "all");
    this.activity = 0;
    /** @type {Set<string>} */
    this.folded = new Set();
    this.chosen = "";
    this.areaWidth = Infinity;
    this.areaHeight = 0;
    this.showDetail = false;
    this.tab = 0;

    this.table = TableState.new(["When", "Result", "Duration", "Turns", "Tokens", "Cost", "Exit", "Summary"], [112, 104, 84, 60, 72, 68, 52, 300], ["Duration", "Turns", "Tokens", "Cost", "Exit"]);
    this.table.set_empty("No runs yet");
    /** @type {RunRow[]} */
    this.runs = []; // of the job `runsFor`, newest first
    this.runsFor = "";
    this.runsAsked = ""; // what was asked for last: an answer to anything before it is old
    this.runsError = ""; // why the runs of `runsErrorFor` could not be read
    this.runsErrorFor = "";
    this.runsGen = 0;
    this.more = ""; // the job that all of its runs are wanted of
    /** @type {RunId | ""} */
    this.run = ""; // the one that is read, of the job `runJob`
    this.runJob = "";
    /** @type {LoadedReport | null} */
    this.report = null;
    this.reading = 0; // of the runs that were opened, the last one

    /** @type {Step[] | null} */
    this.note = null; // the steps of the job `noteOf`, as its note has them
    this.noteOf = "";
    this.noteAsked = "";
    this.noteGen = 0;
    this.saves = 0; // how often a job was: its steps can be others then

    /** In-flight mutating command keys, for double-click dedup. @type {Set<string>} */
    this.busy = new Set();

    this.form = new JobForm(
      cx,
      (id, cx) => (this.saves++, this.pick(cx, id)),
      (cx) => this.letGo(cx),
      () => {
        this.leaving = null;
        if (this.discard.is_open()) this.discard.dismiss(); // there is nothing left to ask about
      },
      () => {
        if (this.run && !this.report) this.read("");
        this.tab = 0;
      },
    );
    this.discard = OverlayState.new("modal");
    /** @type {((cx: AnyContext) => void) | null} */
    this.leaving = null; // what waits for the answer to it
    this.reassign = OverlayState.new("modal");
    this.newOwner = SelectState.new(["none"], ["Standalone"], "none");
    /** @type {JobRow | null} */
    this.reassigned = null;
    this.reassigning = false;
    this.reassignGen = 0;

    this.asked = false;
    this.wantsNew = false;
    /** @type {JobSheet | null} */
    this.sheet = null; // what the core asked of the form, until it is done: `ui.job_sheet`
    this.cancelling = false; // dismissed while an optimistic view.left_tab("all_jobs") is still in flight
    this.dismissedFocus = ""; // stale core focus dismissed locally while offline/disallowed
    this.dismissedLeft = ""; // stale core left_tab dismissed locally while offline/disallowed
    /** @type {{ focus: string, left: string, home: boolean, atlas: boolean, mods: boolean, session: string } | null} */
    this.was = null; // what `follow` read last

    const followOf = (/** @type {State} */ s) => [
      focusOf(s),
      s.views.desk?.left_tab ?? "",
      s.views.desk?.atlas_open === true,
      s.views.desk?.project ?? "",
      s.views.desk?.session ?? "",
      s.ui.atlas_open === true,
      s.ui.jobs_open === true,
      s.ui.plugins_open === true,
    ].join(" ");
    let followKey = followOf(store.getState());
    this.follow();

    const asked = (/** @type {State} */ s) => /** @type {JobSheet | undefined} */ (s.ui.job_sheet);
    let sheet = asked(store.getState())?.n; // (one from before a reload was answered)
    watch((s) => {
      const wanted = asked(s);
      if (wanted && wanted.n !== sheet) this.sheet = wanted;
      return (sheet = wanted?.n);
    });

    // it is always there: closed, nothing of the store draws it
    this.state = watch((s) => {
      const next = followOf(s);
      if (next !== followKey) {
        followKey = next;
        this.follow();
      }
      return this.visible(s) || this.hasDraftModal() ? { ...read(s), wantsNew: this.wantsNew } : null;
    }, shallow);
  }

  /** Whether this panel is open and not locally dismissed/cancelling. @param {State} s */
  visible(s) {
    if (this.cancelling) return false;
    const focus = focusOf(s);
    const left = s.views.desk?.left_tab ?? "";
    const focusOpen = isJobsFocus(focus) && focus !== this.dismissedFocus;
    const leftOpen = LEFT.includes(left) && left !== this.dismissedLeft;
    return s.ui.jobs_open === true || focusOpen || leftOpen;
  }

  hasDraftModal() {
    return this.form.overlay.is_open() || this.reassign.is_open() || this.discard.is_open();
  }

  /** @returns {Read} */
  views() {
    return this.state.value ?? read(store.getState());
  }

  set(cx, fields) {
    Object.assign(this, fields);
    cx.notify();
  }

  /** Sends a mutating command once at a time for `key`, gated on online + authority. @template {PanelCommandName} T @param {AnyContext} cx @param {string} key @param {import("../../lib/store.js").PanelCommand<T>} request @param {(reply: import("../../lib/protocol.gen.js").Commands[T]["reply"] | undefined, cx: import("gpui-kit").AsyncContext) => void} [done] @param {(why: string, ended: import("../../lib/store.js").Ended<T>) => void} [refused] */
  act(cx, key, request, done, refused) {
    if (this.busy.has(key) || !canSend(request.type)) return;
    this.busy.add(key);
    cx.notify();
    ask(
      cx,
      request,
      (reply, cx) => {
        this.busy.delete(key);
        done?.(reply, cx);
      },
      (why, ended) => {
        this.busy.delete(key);
        if (refused) refused(why, ended);
        else if (why) toast(why, ended.end === "unknown" ? "warning" : "danger");
      },
    );
  }

  // ---- what is shown ----

  wanted() {
    return { query: this.search.value(), scope: this.scope.value() ?? "all", activity: ACTIVITIES[this.activity], project: store.getState().views.desk?.project ?? "" };
  }

  listed(v = this.views()) {
    return machines(v.jobs, v.workspaces, v.projects, this.wanted());
  }

  /** This Mac's projects, as the forms offer them: folder, name, id. @returns {[string, string, string][]} */
  projects() {
    const local = Object.values(store.getState().views.projects ?? {}).filter((one) => !machineOf(one.project) && !one.hidden && one.folder);
    return local.map((one) => [one.folder, one.name || one.folder, one.project]);
  }

  /** Where the window went, and whether the core wants a new job. It hears of that in the middle of a change of the store: what it wants done waits for its end. */
  follow() {
    const state = store.getState();
    if (state.ui.jobs_open === true) {
      this.cancelling = false;
      this.dismissedFocus = "";
      this.dismissedLeft = "";
    }
    const focus = focusOf(state);
    if (focus !== this.dismissedFocus) this.dismissedFocus = "";
    const left = state.views.desk?.left_tab ?? "";
    if (left !== this.dismissedLeft) this.dismissedLeft = "";
    if (this.visible(state)) {
      this.dismissedFocus = "";
      this.dismissedLeft = "";
    }
    if (!this.dismissedFocus && !this.dismissedLeft && state.ui.jobs_dismissed === true) {
      Promise.resolve().then(() => setUi({ jobs_dismissed: false }));
    }
    if (LEFT.includes(left) && !this.cancelling && state.ui.jobs_pending === true) {
      Promise.resolve().then(() => setUi({ jobs_pending: null }));
    }
    const { was } = this;
    const now = {
      focus,
      left,
      home: state.views.desk?.atlas_open === true,
      atlas: state.ui.atlas_open === true,
      mods: state.ui.plugins_open === true,
      session: state.views.desk?.session ?? "",
    };
    this.was = now;
    // the project's own Jobs start with its jobs, All jobs with everyone's (a new job asked for says neither). The
    // chats' are not a project's, and what another machine has is not known here.
    if (left !== was?.left && !isJobsFocus(focus) && LEFT.includes(left)) {
      const desk = state.views.desk;
      const projectId = desk?.project;
      const sessionId = desk?.session;
      const localProject = left === "jobs" && projectId && !machineOf(projectId) ? state.views.projects?.[projectId] : undefined;
      const localSession = left === "jobs" && !projectId && sessionId && !machineOf(sessionId) ? state.views.sessions?.[sessionId] : undefined;
      const isChat = !!localSession && !localSession.project && sessionId !== state.views.atlas?.session;
      const own = localProject ? "project" : isChat ? "chats" : "";
      if (own || this.scope.value() === this.given) this.scope.set_value(own || "all");
      this.given = own;
    }
    // Atlas, Mods, another left tab, or a session was asked for after this page was: this one is not to come back over it
    const focusRoot = focus.split(":")[0];
    const away =
      was &&
      ((now.focus !== was.focus && ATLAS.includes(focusRoot)) ||
        (left !== was.left && !LEFT.includes(left)) ||
        (now.home && !was.home) ||
        (now.atlas && !was.atlas) ||
        (now.mods && !was.mods) ||
        (now.session !== was.session && now.session !== ""));
    if (away && state.ui.jobs_open === true) Promise.resolve().then(() => setUi({ jobs_open: false }));
    const asked = focus === "jobs:new" && focus !== this.dismissedFocus;
    this.wantsNew = asked && (this.wantsNew || !this.asked);
    this.asked = asked;
    if (this.visible(state)) return;
    if (this.form.editing && !this.form.unsaved()) this.form.stop(); // (a draft is there again when the page is)
    this.form.drop();
    this.runsAsked = ""; // they are read again when it opens
    this.runsError = "";
    this.runsErrorFor = "";
    this.runsGen++;
    this.noteAsked = "";
    this.noteGen++;
    this.read("");
  }

  /**
   * What a draw found it needs. It may neither send nor open a form, so a timer does, which is this
   * view's own: an answer to what it asks draws this view.
   */
  arrive() {
    if (!this.wantsNew) return;
    this.wantsNew = false;
    this.cx.timer.after(0, (cx) => {
      if (!this.visible(store.getState())) return;
      this.create(cx);
    });
  }

  /** The core's `ShowJobForm` (`ui.job_sheet`): a new job (optionally prefilled with `text`), the edit of `job`, or the end of either. @param {AnyContext} cx @param {JobSheet} sheet */
  answer(cx, { open, job: id, text }) {
    if (!open) return this.form.overlay.is_open() ? this.form.overlay.close() : this.leave(cx, () => {});
    const found = id ? store.getState().views.jobs?.jobs.find((one) => one.job === id && !machineOf(one.job)) : undefined;
    if (id && !found) return;
    this.leave(cx, (cx) => {
      if (!found) return this.begin("", text ?? "");
      this.pick(cx, found.job);
      this.edit(cx, found);
    });
  }

  /** The runs of `job`, while they are what is drawn. @param {JobRow} job */
  wantRuns(job) {
    if (!canSend("job.runs")) return;
    const limit = this.more === job.job ? RUNS_MOST : RUNS_FIRST;
    const wanted = `${job.job} ${job.last?.run ?? ""} ${job.last?.started ?? ""} ${limit}`;
    if (wanted === this.runsAsked) return;
    this.runsAsked = wanted;
    this.runsError = "";
    this.runsErrorFor = "";
    const gen = ++this.runsGen;
    const mine = () => this.runsGen === gen && this.runsAsked === wanted && this.visible(store.getState());
    this.cx.timer.after(0, (cx) => {
      if (!mine() || !canSend("job.runs")) {
        if (this.runsGen === gen && this.runsAsked === wanted) this.runsAsked = "";
        return;
      }
      ask(
        cx,
        { type: "job.runs", job: job.job, limit },
        (reply) => {
          if (!mine()) return;
          this.runsError = "";
          this.runsErrorFor = "";
          this.showRuns(job.job, reply?.runs ?? []);
        },
        (why, ended) => {
          if (!mine()) return;
          if (ended.end === "not_run" && (ended.why === "offline" || ended.why === "link_lost")) {
            this.runsAsked = "";
            return;
          }
          this.runsError = why || "The runs could not be read.";
          this.runsErrorFor = job.job;
          if (why) toast(`The runs could not be read: ${why}`, "danger");
        },
      );
    });
  }

  retryRuns(cx) {
    this.set(cx, { runsAsked: "", runsError: "", runsErrorFor: "" });
  }

  /** Read saved steps for multiline previews or when the core’s single prompt is incomplete. @param {JobRow} job */
  wantSteps(job) {
    if (!canSend("job.list")) return;
    const wanted = [job.job, job.note?.steps ?? 0, job.note?.prompt ?? "", job.last?.run ?? "", this.saves].join(" ");
    if (wanted === this.noteAsked) return;
    this.noteAsked = wanted;
    const gen = ++this.noteGen;
    const mine = () => this.noteGen === gen && this.noteAsked === wanted && this.visible(store.getState());
    const done = (text) => void (mine() && Object.assign(this, { note: readNote(text ?? "").form?.steps ?? null, noteOf: job.job }));
    this.cx.timer.after(0, (cx) => {
      if (!mine() || !canSend("job.list")) {
        if (this.noteGen === gen && this.noteAsked === wanted) this.noteAsked = "";
        return;
      }
      ask(
        cx,
        { type: "job.list", job: job.job },
        (reply) => done(reply?.note?.text ?? ""),
        (_, ended) => {
          if (!mine()) return;
          if (ended.end === "not_run" && (ended.why === "offline" || ended.why === "link_lost")) {
            this.noteAsked = "";
            return;
          }
          done("");
        },
      );
    });
  }

  /** @param {string} id @param {RunRow[]} runs */
  showRuns(id, runs) {
    this.runs = runs;
    this.runsFor = id;
    this.table.set_rows(
      runs.map((row) => {
        const took = row.ended ? Math.max(0, Math.round((row.ended - row.started) / 1000)) : 0;
        const at = row.started || row.scheduled || 0;
        const number = (value, text) => ({ text: value ? text(value) : "–", sort: value ?? 0 });
        return {
          id: row.run,
          cells: [
            { text: at ? moment(at) : row.run, sort: at },
            result(row.status, row.headline)[1],
            { text: duration(took), sort: took },
            number(row.turns, String),
            number(row.tokens, count),
            number(row.cost_usd, (cost) => `$${cost.toFixed(2)}`),
            exitCell(row.exit),
            row.headline ?? "",
          ],
        };
      }),
    );
  }

  // ---- what it does ----

  close() {
    const state = store.getState();
    const focus = focusOf(state);
    const left = state.views.desk?.left_tab ?? "";
    const pending = state.ui.jobs_pending === true;
    const onJobs = LEFT.includes(left);
    this.read("");
    this.runsAsked = "";
    this.runsError = "";
    this.runsErrorFor = "";
    this.runsGen++;
    this.noteAsked = "";
    this.noteGen++;
    const needFocus = isJobsFocus(focus);
    const canFocus = needFocus && canSend("view.focus", state);
    if (needFocus && !canFocus) this.dismissedFocus = focus;
    const canLeft = (onJobs || pending) && canSend("view.left_tab", state);
    if (onJobs && !canLeft) this.dismissedLeft = left;
    if (pending && !onJobs && canLeft) this.cancelling = true;
    const dismissed = !!(this.dismissedFocus || this.dismissedLeft);
    setUi({ jobs_open: false, jobs_dismissed: dismissed, ...(pending ? { jobs_pending: null } : {}) });
    if (canFocus) ask(this.cx, { type: "view.focus", widget: "" });
    if (canLeft) {
      ask(this.cx, { type: "view.left_tab", tab: "sessions", keep_layout: true }, () => (this.cancelling = false), () => (this.cancelling = false));
    }
    this.cx.notify();
  }

  /** The core keeps the focus it gave: until it is let go, asking for a new job again changes nothing. */
  letGo(cx) {
    const s = store.getState();
    if (focusOf(s) === "jobs:new" && canSend("view.focus", s)) ask(cx, { type: "view.focus", widget: "" });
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

  /** Whether no job can be kept. */
  homeless(v = this.views()) {
    if (v.jobs?.no_folder !== undefined) return v.jobs.no_folder;
    if (!v.settings) return false;
    return !v.settings.folders.some((one) => one.folder === "main" || one.folder === "jobs");
  }

  create(cx) {
    if (this.homeless()) return this.act(cx, "setup", { type: "setup.open", open: true }); // it could not be kept
    if (!canSend("job.save")) return;
    this.leave(cx, () => this.begin());
  }

  begin(owner = "", text = "") {
    const { desk, projects } = store.getState().views;
    const here = desk?.project && !machineOf(desk.project) ? projects?.[desk.project] : undefined;
    this.form.create(this.projects(), owner || here?.folder, text);
  }

  choose(cx, key) {
    if (key !== this.form.editing) this.leave(cx, (cx) => this.pick(cx, key));
  }

  pick(cx, key) {
    Object.assign(this, { chosen: key, tab: 0, showDetail: true, ...(this.runsError ? { runsAsked: "", runsError: "", runsErrorFor: "" } : {}) });
    this.read("");
    cx.notify();
  }

  /** Shows `run` of the job `id`, "" for none of them. Another job can have a run of the same name: what this gives back is which reading it is. @param {RunId | ""} run */
  read(run, id = "") {
    Object.assign(this, { run, runJob: id, report: null });
    return ++this.reading;
  }

  /** Reads what a run said, and marks it read once the report is shown. @param {AnyContext} cx @param {JobRow} job @param {RunId} run */
  open(cx, job, run) {
    const turn = this.read(run, job.job);
    this.showTab(1, cx);
    const isCurrent = () => turn === this.reading && this.run === run && this.runJob === job.job && this.tab === 1 && this.visible(store.getState());
    const mine = (/** @type {LoadedReport} */ report) => {
      if (isCurrent()) this.report = report;
    };
    const s = store.getState();
    if (canSend("job.report", s)) {
      ask(
        cx,
        { type: "job.report", job: job.job, run },
        (reply, cx) => {
          if (!reply || !isCurrent()) return;
          this.report = reply;
          if (canSend("job.mark_read")) ask(cx, { type: "job.mark_read", which: { job: job.job }, run });
        },
        (error) => mine({ error: error || "The report could not be read." }),
      );
    } else {
      mine({ error: isOffline(s) ? "Deckhand is not connected, so nothing was done." : "That cannot be done from here." });
    }
  }

  /** @param {AnyContext} cx @param {JobRow} job @param {RunId} [run] */
  followUp(cx, job, run) {
    this.act(cx, `follow-up:${job.job}:${run ?? ""}`, { type: "job.follow_up", job: job.job, ...(run ? { run } : {}) }, (_, cx) => {
      this.close();
      if (canSend("view.focus")) ask(cx, { type: "view.focus", widget: "atlas:chat" }); // the core wrote it into Atlas's chat, not on its page
    });
  }

  /**
   * Where a run's session is now: open, in the history of a project, or nowhere.
   * @param {RunSession} one
   * @returns {PanelCommand<"session.focus"> | PanelCommand<"session.open"> | null}
   */
  way({ session, conversation, project, folder }) {
    const sessions = this.views().sessions ?? {};
    if (session && sessions[session]) return { type: "session.focus", session };
    if (conversation) {
      const open = Object.values(sessions).find((one) => one.conversation === conversation);
      if (open) return { type: "session.focus", session: open.session };
      const resolved = project || /** @type {ProjectId | undefined} */ (this.projects().find(([cwd]) => cwd === folder)?.[2]);
      return { type: "session.open", conversation, ...(resolved ? { project: resolved } : {}) };
    }
    return null;
  }

  /** Opens the note of a broken item (a `BrokenNote` without an id, or a broken `JobRow`). @param {AnyContext} cx @param {ListedItem} item */
  openNote(cx, item) {
    const onRefused = (why, ended) => {
      if (ended.end === "refused" && ended.refusal.code === "not_found") toast("The notes changed meanwhile. Choose the job again.", "danger");
      else if (why) toast(why, ended.end === "unknown" ? "warning" : "danger");
    };
    if (item.kind === "broken") {
      this.act(cx, `open-broken:${item.broken.note}`, { type: "file.open", path: item.broken.note }, () => this.close(), onRefused);
      return;
    }
    const { job } = item;
    if (job.path) this.act(cx, `open-broken:${job.job}`, { type: "file.open", path: job.path }, () => this.close(), onRefused);
    else this.act(cx, `open-broken:${job.job}`, { type: "job.open", job: job.job, what: "note" }, () => this.close(), onRefused);
  }

  /** @param {AnyContext} cx @param {JobRow} job */
  askOwner(cx, job) {
    const owners = [["none", "Standalone"], ["atlas", "Atlas"], ["chats", "Chats"], ...this.projects().map(([, name, id]) => [id, name])];
    this.newOwner.set_options(owners.map(([value, label]) => ({ value, label })));
    const current = job.owner?.kind === "project" ? job.owner.project : job.owner?.kind === "atlas" || job.owner?.kind === "chats" ? job.owner.kind : "none";
    this.newOwner.set_value(current);
    this.reassigned = job; // of this question alone: the answer to an earlier one does not close it
    this.reassignGen++;
    this.reassigning = false;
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
    const s = store.getState();
    if (!this.visible(s)) {
      // a form that is open holds a draft: it is finished first, over whatever came in the page's place
      return this.hasDraftModal() ? div().child(this.form.render()).child(this.ownerForm(this.views())).child(this.question()) : div().hidden();
    }
    this.arrive();
    const v = this.views();
    const jobs = v.jobs;
    const allCount = (jobs?.jobs.length ?? 0) + (jobs?.broken.length ?? 0);
    const listed = this.listed(v);
    const shown = listed.flatMap((one) => one.jobs);
    // A filter or refresh may remove a row. Never replace an open draft with the next match.
    const editing = this.form.editing;
    const chosen = shown.find((item) => keyOf(item) === (editing || this.chosen));
    const current = chosen ?? (editing ? undefined : shown[0]);
    const detailOnly = this.compact && (!!editing || (this.showDetail && !!chosen));
    return page(
      Stack.new()
        .size_full()
        .spacing("none")
        .child(
          WorkspacePage.new("jobs-page", ["Jobs"]).top_bar(this.header(v, detailOnly))
            .child(
              Stack.new()
                .size_full()
                .spacing("none")
                .when(v.offline && !this.form.editing && allCount > 0, (el) => el.child(Row.new().inset("lg", "sm").child(Text.new(about(true, "")).size("sm").ink("warning").wrap())))
                .child(
                  Stack.new()
                    .flex_1()
                    .min_h_0()
                    .child(editing || allCount ? this.list(v, listed, shown.length, current, detailOnly) : jobs ? this.first(v) : this.unread(v)),
                ),
            ),
        )
        .when(this.form.overlay.is_open(), (el) => el.child(this.form.render()))
        .when(this.reassign.is_open(), (el) => el.child(this.ownerForm(v)))
        .when(this.discard.is_open(), (el) => el.child(this.question())),
    ).id("jobs-area").on_size_change(({ width, height }, cx) => {
      // Measure the work area, not the whole window: the Bridge can take most of a small window.
      if (width !== this.areaWidth || height !== this.areaHeight) this.set(cx, { areaWidth: width, areaHeight: height });
    });
  }

  closeButton() {
    return IconButton.new("jobs-close", "close", "Close Jobs").on_click((_, cx) => this.leave(cx, () => this.close()));
  }

  /** @param {Read} v */
  header(v, detailOnly) {
    const jobs = v.jobs;
    const hasRunningLocal = jobs?.jobs.some((job) => !machineOf(job.job) && !!job.current) ?? false;
    const header = HeaderBar.new().min_h(45).when(!!this.titleHere.value, (el) => el.child(titleSpace(this.titleHere.value)));
    if (detailOnly) {
      return header.child(Row.new().flex_1().inset("md", "xs").justify("between")
        .child(Button.new("jobs-back").icon("arrow-left").label("Back to jobs").variant("ghost").on_click((_, cx) => this.leave(cx, (cx) => {
          this.read("");
          this.set(cx, { showDetail: false });
        })))
        .when(jobs?.paused, (el) => el.child(StatusPill.new("warning", "All jobs paused")))
        .child(this.closeButton()));
    }
    const otherMachines = jobs?.jobs.filter((one) => machineOf(one.job) !== "").length ?? 0;
    const summary = Row.new().spacing("sm").flex_wrap()
      .child(Icon.new("calendar").ink("warning"))
      .child(Text.new("Jobs").size("lg").weight("semibold"))
      .when(!!jobs?.unread, (el) => el.child(Badge.new(`${jobs.unread} unread`).tone("accent")))
      .when(!!jobs, (el) => el.child(jobs.paused ? StatusPill.new("warning", "All jobs paused") : StatusPill.new("success", "Schedules on")))
      .when(jobs?.limit_reached, (el) => el.child(StatusPill.new("danger", "Spending limit reached")))
      .when(otherMachines, (el) => el.child(Text.new(`${otherMachines} on other machines`).size("sm").ink("muted")));
    const actions = Row.new().spacing("xs").flex_wrap()
      .when(hasRunningLocal, (el) =>
        el.child(
          Button.new("jobs-stop")
            .label("Stop all runs")
            .icon("square")
            .variant("ghost")
            .disabled(!may(v, "job.stop") || this.busy.has("all:stop"))
            .on_click((_, cx) => this.act(cx, "all:stop", { type: "job.stop", which: { all: true } })),
        ),
      )
      .when(!!jobs, (el) =>
        el.child(
          jobs.paused
            ? Button.new("jobs-resume")
                .label("Resume all")
                .icon("play")
                .disabled(!may(v, "job.resume") || this.busy.has("all:resume"))
                .on_click((_, cx) => this.act(cx, "all:resume", { type: "job.resume", which: { all: true } }))
            : Button.new("jobs-pause")
                .label("Pause all")
                .icon("pause")
                .tooltip(PAUSING)
                .variant("ghost")
                .disabled(!may(v, "job.pause") || this.busy.has("all:pause"))
                .on_click((_, cx) => this.act(cx, "all:pause", { type: "job.pause", which: { all: true } })),
        ),
      )
      .when(!!jobs && !this.homeless(v), (el) =>
        el.child(Button.new("jobs-new").label("New job").icon("plus").variant("primary").disabled(!may(v, "job.save")).on_click((_, cx) => this.create(cx))),
      );
    return header.child(
      Row.new().flex_1().min_w_0().inset("lg", "sm").spacing("sm")
        .child(Row.new().flex_1().min_w_0().flex_wrap().justify("between").spacing("sm").child(summary).child(actions))
        .child(this.closeButton().flex_none()),
    );
  }

  /** @param {Read} v */
  unread(v) {
    return Stack.new()
      .size_full()
      .align("center")
      .justify("center")
      .inset("xl")
      .child(EmptyState.new("Not read yet").icon("calendar").description(about(v.offline, "They are listed here as soon as Deckhand has them.")));
  }

  /** @param {Read} v */
  first(v) {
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
            this.homeless(v)
              ? EmptyState.new("Jobs need a main folder")
                  .icon("folder")
                  .description("Choose a main folder in setup. Deckhand saves each job there as a note.")
                  .action(Button.new("jobs-setup").label("Set up Deckhand…").variant("primary").disabled(!may(v, "setup.open") || this.busy.has("setup")).on_click((_, cx) => this.create(cx)))
              : EmptyState.new("No jobs yet")
                  .icon("calendar")
                  .description("Run a pi prompt on demand or on a schedule. Each job runs in its owner’s folder on this Mac.")
                  .action(Button.new("jobs-first").label("New job").variant("primary").disabled(!may(v, "job.save")).on_click((_, cx) => this.create(cx))),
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

  /** @param {Read} v @param {ReturnType<typeof machines>} listed @param {number} count @param {ListedItem | undefined} current @param {boolean} detailOnly */
  list(v, listed, count, current, detailOnly) {
    const editing = this.form.editing;
    const filtered = this.search.value() !== "" || this.scope.value() !== "all" || this.activity > 0;
    const detail = () => editing ? this.editor(editing, v) : current.machine ? this.remote(current, listed) : unnamed(current) ? this.broken(current, v) : this.detail(/** @type {import("./words.js").ListedJob} */ (current).job, v);
    if (detailOnly) return detail();
    const several = listed.length > 1;
    const rows = listed.flatMap((group) => {
      const folded = several && this.folded.has(group.machine);
      const head = Row.new()
        .spacing("xs")
        .inset("sm", "xs")
        .label(`${folded ? "Show" : "Hide"} the jobs on ${group.name}`)
        .on_click((_, cx) => (this.folded.has(group.machine) ? this.folded.delete(group.machine) : this.folded.add(group.machine), cx.notify()))
        .child(Icon.new(folded ? "chevron-right" : "chevron-down").size("sm").ink("muted"))
        .child(Tooltip.new(group.name).flex_1().min_w_0().child(Text.new(group.name).size("sm").weight("medium").ink("secondary")))
        .child(Text.new(String(group.jobs.length)).size("sm").ink("muted"));
      return [...(several ? [head] : []), ...(folded ? [] : group.jobs.map((item) => this.row(item, keyOf(item) === (current ? keyOf(current) : ""))))];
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
    const shell = ListDetailShell.new("jobs-list", "All jobs", this.search).count(count).list_width(300, 296, Math.min(420, this.areaWidth - 300))
      .empty_list("No jobs match", "Clear the filters to see every job.")
      .empty_detail("No job selected", "Choose one to see its runs.")
      .when(editing || current, (el) => el.detail(detail()));
    for (const filter of filters) shell.filter(filter);
    for (const row of rows) shell.row(row);
    return shell;
  }

  /** Keep the original job's run context even when a filter hides its row. @param {string} jobId @param {Read} v */
  editor(jobId, v) {
    const asNote = (cx) => this.act(cx, `open-note:${jobId}`, { type: "job.open", job: jobId, what: "note" }, () => this.close());
    const matches = v.jobs?.jobs.filter((job) => job.job === jobId) ?? [];
    const job = matches.length === 1 && !matches[0].broken && !machineOf(jobId) ? matches[0] : null;
    const runs = job && this.tab === 1;
    const context = job && Row.new().flex_none().inset("md", "xs").spacing("sm").flex_wrap().justify("between")
      .child(this.tabs())
      .child(Row.new().spacing("xs").flex_wrap()
        .child(StatusPill.new(...status({ kind: "job", job, machine: "" })))
        .when(job.last?.started, (el) => el.child(Text.new(`Last run ${moment(job.last?.started)}`).size("xs").ink("muted"))));
    return this.form.inline((cx) => this.leave(cx, () => {}), (cx) => this.leave(cx, asNote), {
      context, compact: this.compact,
      side: job && !runs && this.wide ? this.side(job, v, this.form) : null,
      history: runs && ScrollArea.new("job-form-runs").child(Stack.new().inset("md").child(this.history(job, v))),
    });
  }

  showTab(tab, cx) {
    // The field that held the keyboard may leave the tree when a tab changes.
    if (this.form.editing && tab !== this.tab) this.form.keys.focus();
    if (tab !== 1 && this.run && !this.report) this.read("");
    this.set(cx, { tab, ...(this.runsError ? { runsAsked: "", runsError: "", runsErrorFor: "" } : {}) });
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

  /** @param {ListedItem} item @param {boolean} selected */
  row(item, selected) {
    const [tone, word] = status(item);
    const title = nameOf(item);
    const subtitle =
      item.kind === "broken"
        ? item.broken.note
        : [item.job.paused ? "Paused" : item.job.enabled ? item.job.schedule_words || item.job.schedule : "Off", owner(item.job)].filter(Boolean).join(" · ");
    const unread = item.kind === "job" ? item.job.unread : 0;
    return Row.new()
      .spacing("sm")
      .inset("sm")
      .label(`${title}, ${word}`)
      .selected(selected)
      .on_click((_, cx) => this.choose(cx, keyOf(item)))
      .child(
        Stack.new()
          .spacing("xxs")
          .flex_1()
          .min_w_0()
          .child(Tooltip.new(title).min_w_0().child(Text.new(title).weight(selected ? "semibold" : "medium")))
          .child(Row.new().spacing("xs")
            .child(Text.new(subtitle).size("xs").ink("muted").flex_1().min_w_0())
            .when(unread > 0, (el) => el.child(Badge.new(String(unread)).tone("accent")))
            .child(StatusPill.new(tone, word))),
      );
  }

  /** The user's part of a job's last run. @param {JobRow} job */
  needs(job, ...actions) {
    const lines = (job.last?.needs_you ?? []).length > 0 ? job.last.needs_you : [job.last?.headline].filter(Boolean);
    return Card.new()
      .child(Row.new().spacing("sm").child(Icon.new("circle-alert").ink("warning")).child(Text.new("Needs you").weight("semibold")))
      .children(lines.map((line) => Text.new(`• ${line}`).wrap()))
      .when(actions.length > 0, (el) => el.child(Row.new().spacing("sm").flex_wrap().children(actions)));
  }

  /** @param {ListedItem} item */
  heading(item, ...actions) {
    const title = nameOf(item);
    const aboutText = item.kind === "broken" ? item.broken.note : [item.job.schedule_words || item.job.schedule, owner(item.job), item.job.folder].filter(Boolean).join(" · ");
    return Row.new()
      .align("center")
      .justify("between")
      .spacing("md")
      .flex_wrap()
      .child(
        Stack.new()
          .spacing("xxs")
          .min_w_0()
          .child(
            Row.new()
              .spacing("sm").flex_wrap()
              .child(Text.new(title).size("lg").weight("semibold").wrap())
              .child(StatusPill.new(...status(item)))
              .when(item.kind === "job" && item.job.paused, (el) => el.child(StatusPill.new(...schedule(/** @type {import("./words.js").ListedJob} */ (item).job)))),
          )
          .child(Text.new(aboutText).size("sm").ink("muted").wrap()),
      )
      .when(actions.length, (el) => el.child(Row.new().spacing("xs").flex_wrap().children(actions)));
  }

  /** A job of another machine: its id says nothing here, so there is nothing to press. @param {ListedItem} item @param {{ machine: string, name: string }[]} listed */
  remote(item, listed) {
    const job = /** @type {import("./words.js").ListedJob} */ (item).job;
    const machineName = listed.find((one) => one.machine === item.machine)?.name ?? item.machine;
    return ScrollArea.new("jobs-remote").child(
      Stack.new()
        .spacing("lg")
        .inset("lg")
        .child(this.heading(item))
        .child(Text.new(`On ${machineName}. Change it there: this Mac only shows it.`).ink("muted").wrap())
        .when(needsYou(job), (el) => el.child(this.needs(job)))
        .child(Card.new().child(KeyValueRow.new("Last run", job.last?.headline || sentence(job.last?.status) || "Not run yet"))),
    );
  }

  /** A job that a command would miss, or take another one for: there is only its note to open, and its run to stop when its id is its own. @param {ListedItem} item @param {Read} v */
  broken(item, v) {
    const isRunningJob = item.kind === "job" && !!item.job.current && alone(item);
    const canFix = item.kind === "broken" || !!item.job.path ? may(v, "file.open") : may(v, "job.open");
    const fixKey = item.kind === "broken" ? `open-broken:${item.broken.note}` : `open-broken:${item.job.job}`;
    const bar = [
      ...(isRunningJob ? [this.stopRun(/** @type {import("./words.js").ListedJob} */ (item).job, v)] : []),
      Button.new("job-fix").label("Open its note").icon("file-text").variant("primary").disabled(!canFix || this.busy.has(fixKey)).on_click((_, cx) => this.openNote(cx, item)),
    ];
    const error = item.kind === "broken" ? item.broken.why : item.job.broken;
    return ScrollArea.new("jobs-broken").child(
      Stack.new()
        .spacing("lg")
        .inset("lg")
        .child(this.heading(item, ...bar))
        .child(Text.new(unnamed(item)).ink("warning").wrap())
        .when(error, (el) => el.child(Text.new(error).ink("danger").wrap())),
    );
  }

  /** @param {JobRow} job @param {Read} v */
  stopRun(job, v) {
    const key = `job:${job.job}:stop`;
    return Button.new("job-stop")
      .label("Stop run")
      .icon("square")
      .variant("danger")
      .disabled(!may(v, "job.stop") || this.busy.has(key))
      .on_click((_, cx) => this.act(cx, key, { type: "job.stop", which: { job: job.job } }));
  }

  /** @param {AnyContext} cx @param {JobRow} job */
  edit(cx, job, /** @type {number | "settings" | "add"} */ step = 0) {
    this.chosen = job.job;
    this.showDetail = true;
    this.form.edit(cx, job, this.projects(), step);
  }

  /** @param {JobRow} job @param {Read} v */
  detail(job, v) {
    const press = (id, icon, label, key, /** @type {PanelCommand} */ request) =>
      IconButton.new(id, icon, label).disabled(!may(v, request.type) || this.busy.has(key)).on_click((_, cx) => this.act(cx, key, request));
    const paused = v.jobs?.paused === true;
    const running = !!job.current;
    const item = /** @type {import("./words.js").ListedJob} */ ({ kind: "job", job, machine: "" });
    const bar = [
      running
        ? this.stopRun(job, v)
        : Button.new("job-run")
            .label("Run now")
            .icon("play")
            .variant("primary")
            .disabled(paused || !may(v, "job.run") || this.busy.has(`job:${job.job}:run`))
            .tooltip(paused ? "All jobs are paused. Resume them first." : "Run it at once")
            .on_click((_, cx) => this.act(cx, `job:${job.job}:run`, { type: "job.run", job: job.job })),
      Button.new("job-edit").label("Edit").icon("pencil").tooltip("Edit this job’s name and steps").disabled(!may(v, "job.list") || !may(v, "job.save")).on_click((_, cx) => this.edit(cx, job)),
      job.paused
        ? press("job-resume", "play", "Resume this job", `job:${job.job}:resume`, { type: "job.resume", which: { job: job.job } })
        : press("job-pause", "pause", `Pause this job. ${PAUSING}`, `job:${job.job}:pause`, { type: "job.pause", which: { job: job.job } }),
      IconButton.new("job-note", "file-text", "Edit as note")
        .disabled(!may(v, "job.open") || this.busy.has(`job:${job.job}:note`))
        .on_click((_, cx) => this.act(cx, `job:${job.job}:note`, { type: "job.open", job: job.job, what: "note" }, () => this.close())),
      IconButton.new("job-owner", "folder-input", "Change owner").disabled(!may(v, "job.set_owner")).on_click((_, cx) => this.askOwner(cx, job)),
      // the core asks first, and the window shows its question
      press("job-delete", "trash", running ? "Stop the run before deleting this job" : "Delete: its note goes to the Trash", `job:${job.job}:trash`, { type: "job.trash", job: job.job }).disabled(running || !may(v, "job.trash") || this.busy.has(`job:${job.job}:trash`)),
    ];
    const notices = Stack.new().spacing("sm")
        .when(this.tab === 0 && needsYou(job), (el) =>
          el.child(
            this.needs(
              job,
              Button.new("job-ask")
                .label("Ask Atlas")
                .variant("primary")
                .disabled(!may(v, "job.follow_up") || this.busy.has(`follow-up:${job.job}:`))
                .on_click((_, cx) => this.followUp(cx, job)),
              ...(job.last?.run ? [Button.new("job-last").label("View output").on_click((_, cx) => this.open(cx, job, job.last.run))] : []),
              Button.new("job-handled")
                .label("Mark handled")
                .variant("ghost")
                .disabled(!may(v, "job.mark_read") || this.busy.has(`job:${job.job}:handled`))
                .on_click((_, cx) => this.act(cx, `job:${job.job}:handled`, { type: "job.mark_read", which: { job: job.job }, handled: true })),
            ),
          ),
        )
        .when(job.current?.progress, (el) => el.child(Text.new(job.current.progress).ink("accent").wrap()))
        .when(job.paused_why, (el) => el.child(Text.new(job.paused_why).ink("warning").wrap()))
        .children((job.warnings ?? []).map((line) => Text.new(line).ink("warning").wrap()));
    const header = Stack.new().flex_none().spacing("md").inset("md").child(this.heading(item, ...bar)).child(this.tabs());
    const content = Stack.new().inset("lg", "sm").spacing("sm").child(notices);
    if (this.wide && this.tab === 0) {
      const steps = ScrollArea.new(`job-steps-${job.job}`).child(content.child(this.steps(job, v)));
      return Stack.new().size_full().child(header).child(Divider.new()).child(columns(steps, this.side(job, v)));
    }
    return ScrollArea.new(`jobs-detail-${job.job}`).child(Stack.new().child(header).child(content.child(this.tab === 0 ? this.overview(job, v) : this.history(job, v))));
  }

  /** @param {JobRow} job @param {Read} v @param {import("./note.js").FormValues} [draft] */
  facts(job, v, draft = null) {
    const paused = v.jobs?.paused === true;
    const limits = v.jobs?.limits;
    const note = job.note;
    const next = paused ? "All jobs are paused" : job.paused ? "Paused" : !job.enabled ? "Only when you run it" : job.next ? moment(job.next) : "Only when you run it";
    const took = (seconds) => (seconds ? duration(seconds).replace(/ 00[sm]$/, "") : "No limit");
    const access = draft?.access ?? note?.access;
    const notify = draft?.notify ?? note?.notify;
    const facts = [
      ["Access", { read: "Read only", workspace: "Workspace", full: "Full" }[access] ?? access],
      ["Notify", { attention: "Needs attention", always: "Always", never: "Never" }[notify] ?? notify],
      ["Model", (draft?.steps.length ?? note?.steps) ? (draft?.model ?? note?.model) || "pi default" : ""],
      ["Max turns", String((draft?.max_turns ?? note?.run_turns) || limits?.run_turns || "No limit")],
      ["Timeout", draft ? draft.timeout || took(limits?.run_seconds) : took(note?.run_seconds || limits?.run_seconds)],
    ];
    return { next, facts: facts.filter(([, value]) => value) };
  }

  /** @param {JobRow} job @param {Read} v */
  enabled(job, v) {
    const enabledKey = `job:${job.job}:enabled`;
    return Switch.new("job-enabled").label("Enabled").checked(!!job.enabled)
      .disabled(!may(v, "job.set_enabled") || this.busy.has(enabledKey))
      .on_change((on, cx) => this.act(cx, enabledKey, { type: "job.set_enabled", job: job.job, on }));
  }

  /** A job's saved run history stays in sight while its steps are edited. @param {JobRow} job @param {Read} v @param {JobForm} [form] */
  side(job, v, form = null) {
    const draft = form?.values();
    const { next, facts } = this.facts(job, v, draft);
    const belongs = form ? form.ownerName() : owner(job);
    const scheduleLabel = form ? form.when() : job.schedule_words || job.schedule;
    const summary = Card.new().spacing("md")
      .child(Row.new().spacing("sm").justify("between").flex_wrap()
        .child(Button.new("job-settings").label("Schedule & settings").icon("sliders-horizontal").variant("ghost").disabled(!form && (!may(v, "job.list") || !may(v, "job.save"))).on_click((_, cx) => form ? form.choose(cx, "") : this.edit(cx, job, "settings")))
        .child(form ? StatusPill.new(form.enabled === "true" ? "success" : "neutral", form.enabled === "true" ? "Enabled" : "Disabled")
          : this.enabled(job, v)))
      .child(Divider.new())
      .child(Row.new().spacing("sm").child(Icon.new("calendar").ink("warning")).child(Text.new(scheduleLabel).weight("semibold").flex_1().min_w_0().wrap()))
      .child(KeyValueRow.new(form?.dirty() ? "Saved next run" : "Next run", next))
      .child(KeyValueRow.new("Owner", belongs))
      .child(KeyValueRow.new("Runs in", (draft ?? job).folder || "Owner’s folder").mono())
      .child(Divider.new())
      .children(facts.map(([name, value]) => KeyValueRow.new(name, value)));
    return {
      id: job.job, summary, runs: this.recent(job),
      width: Math.min(480, Math.max(360, Math.round(this.areaWidth * 0.24))),
      editorHeight: Math.min(580, Math.max(260, Math.round(this.areaHeight * 0.43))),
    };
  }

  /** @param {JobRow} job */
  recent(job) {
    if (job.last?.run || job.current) this.wantRuns(job);
    const rows = this.runsFor === job.job ? this.runs.slice(0, 4) : [];
    return Card.new().spacing("sm")
      .child(Row.new().spacing("sm").child(Icon.new("clock").ink("secondary")).child(Text.new("Recent runs").weight("semibold").flex_1())
        .child(Button.new("job-all-runs").label("View all").size("sm").variant("ghost").on_click((_, cx) => this.showTab(1, cx))))
      .when(job.last?.headline, (el) => el.child(Text.new(job.last?.headline).size("sm").ink("secondary").wrap()))
      .children(rows.map((meta, i) => Row.new().id(`recent-run-${i}`).label(`View output for ${meta.run}`).inset("xs", "sm").spacing("sm").flex_wrap()
        .on_click((_, cx) => this.open(cx, job, meta.run))
        .child(Text.new(meta.started || meta.scheduled ? moment(meta.started || meta.scheduled) : meta.run).size("sm").flex_1().min_w_0().wrap())
        .child(StatusPill.new(...result(meta.status, meta.headline)))
        .when(meta.ended && meta.started, (el) => el.child(Text.new(duration((meta.ended - meta.started) / 1000)).size("xs").mono().ink("muted")))
        .child(Icon.new("chevron-right").size("sm").ink("muted"))))
      .when(!rows.length, (el) => el.child(Text.new(job.last?.started ? `Last run ${moment(job.last?.started)}` : job.current ? "Running now" : "No runs yet").size("sm").ink("muted")))
      .when(job.last?.run && !needsYou(job), (el) => el.child(Row.new().child(Button.new("job-last").label("View output").size("sm").on_click((_, cx) => this.open(cx, job, job.last?.run)))));
  }

  /** @param {JobRow} job @param {Read} v */
  overview(job, v) {
    const { next, facts } = this.facts(job, v);
    const part = (title, ...what) => Stack.new().spacing("xxs").child(Text.new(title).size("sm").ink("muted")).children(what);
    const settings = Card.new().spacing("sm")
      .child(Row.new().justify("between").flex_wrap().spacing("xs")
        .child(Button.new("job-settings").label("Schedule & settings").icon("sliders-horizontal").size("sm").variant("ghost").disabled(!may(v, "job.list") || !may(v, "job.save")).on_click((_, cx) => this.edit(cx, job, "settings")))
        .child(this.enabled(job, v)))
      .child(Row.new().align("start").spacing("md").flex_wrap()
        .child(part("Next run", Text.new(next).weight("medium").wrap()).flex_1().flex_basis(130).min_w_0())
        .child(part("Last run", Text.new(job.last?.started ? moment(job.last?.started) : "Not run yet").weight("medium").wrap()).flex_1().flex_basis(130).min_w_0())
        .when(job.last?.run && !needsYou(job), (el) => el.child(Button.new("job-last").label("View output").size("sm").on_click((_, cx) => this.open(cx, job, job.last?.run)))))
      .when(job.last?.headline && !needsYou(job), (el) => el.child(Text.new(job.last?.headline).size("sm").ink("secondary").wrap()))
      .child(Divider.new())
      .child(Row.new().align("start").spacing("md").flex_wrap().justify("between").children(facts.map(([name, value]) => part(name, Text.new(value).wrap()))));
    return Stack.new().spacing("md").child(settings).child(this.steps(job, v));
  }

  /** What it does, from the first step to the last. One is pressed to edit it. @param {JobRow} job @param {Read} v */
  steps(job, v) {
    const stepCount = job.note?.steps ?? 0;
    const canRead = may(v, "job.list");
    const full = stepCount > 1 || (stepCount === 1 && this.wide);
    if (full && canRead) this.wantSteps(job);
    const waits = full && canRead && this.noteOf !== job.job;
    const loaded = full && this.noteOf === job.job ? this.note : null;
    // where they cannot be read or listed there is what the core says of its first prompt
    const steps = waits ? [] : loaded ?? (job.note?.prompt ? [{ kind: /** @type {const} */ ("prompt"), name: "", text: job.note.prompt }] : []);
    const canEdit = may(v, "job.list") && may(v, "job.save");
    return Section.new("Steps")
      .count(stepCount || steps.length)
      .spacing(this.wide ? "lg" : "sm")
      .action(Button.new("job-add-step").label("Add step").icon("plus").size("sm").variant("ghost").disabled(!canEdit || stepCount >= STEPS_MAX).on_click((_, cx) => this.edit(cx, job, "add")))
      .children(
        steps.map(({ kind, name, text }, i) => this.wide
          ? preview(`job-step-${i}`, i, kind, name, text, `Edit step ${i + 1}: ${name || TITLES[kind]}`, (cx) => this.edit(cx, job, loaded ? i : 0)).disabled(!canEdit)
          : Row.new()
            .id(`job-step-${i}`)
            .align("start")
            .spacing("sm")
            .inset("sm")
            .label(`Edit step ${i + 1}: ${name || TITLES[kind]}`)
            .disabled(!canEdit)
            .on_click((_, cx) => this.edit(cx, job, loaded ? i : 0))
            .child(Text.new(String(i + 1)).ink("muted").mono())
            .child(
              Stack.new()
                .flex_1()
                .min_w_0()
                .spacing("xxs")
                .child(Row.new().spacing("sm").child(Icon.new(STEP_ICONS[kind]).ink(STEP_INK[kind])).child(Text.new(name ? `${TITLES[kind]} · ${name}` : TITLES[kind]).weight("medium").min_w_0()))
                .child(Text.new(loaded ? firstLine(text, kind === "script") || "Empty" : text).size("sm").ink("secondary").mono(kind === "script").wrap(!loaded)),
            )
            .child(Icon.new("chevron-right").size("sm").ink("muted")),
        ),
      )
      .when(waits, (el) => el.child(Text.new("Reading them…").size("sm").ink("muted")))
      .when(stepCount > 1 && !waits && !loaded, (el) => el.child(Text.new(`It has ${stepCount} steps. This is its first prompt.`).size("sm").ink("muted")));
  }

  /** @param {JobRow} job @param {Read} v */
  history(job, v) {
    this.wantRuns(job);
    const loaded = this.runsFor === job.job;
    const failed = this.runsErrorFor === job.job && this.runsError !== "";
    const going = job.current;
    const canRead = may(v, "job.runs");
    const elapsed = going ? Math.max(0, Math.round((Date.now() - going.started) / 1000)) : 0;
    return Stack.new()
      .spacing("lg")
      .when(this.run && this.runJob === job.job, (el) => el.child(this.output(job, v)))
      .when(going, (el) =>
        el.child(
          Card.new()
            .child(Row.new().spacing("sm").flex_wrap().child(StatusPill.new("accent", "Running now")).child(Text.new(`${duration(elapsed)} · ${plural(going.turns ?? 0, "turn")}`).size("sm").ink("muted")))
            .child(Text.new(going.output || "No output yet").size("sm").ink("secondary").mono().wrap()),
        ),
      )
      .child(Row.new().flex_wrap().spacing("sm").child(Text.new("Run history").weight("semibold"))
        .when(loaded && this.runs.length, (el) => el.child(Text.new("Select a run to see its output.").size("sm").ink("muted").wrap())))
      .when(failed, (el) =>
        el.child(
          Row.new()
            .align("center")
            .spacing("sm").flex_wrap()
            .child(Text.new(`The runs could not be read: ${this.runsError}`).ink("danger").wrap())
            .child(Button.new("runs-retry").label("Try again").size("sm").variant("ghost").disabled(!canRead).on_click((_, cx) => this.retryRuns(cx))),
        ),
      )
      .when(loaded || !failed, (el) =>
        el.child(
          loaded
            ? div().h(Math.min(360, 48 + Math.max(1, this.runs.length) * 28)).child(DataTable.new(this.table, `Runs of ${job.name}`).density("compact").on_select((run, cx) => this.open(cx, job, /** @type {RunId} */ (run))))
            : Text.new(canRead ? "Reading its runs…" : about(v.offline, "Runs cannot be read from here.")).ink("muted"),
        ),
      )
      .when(loaded && this.more !== job.job && this.runs.length >= RUNS_FIRST && canRead, (el) =>
        el.child(Row.new().child(Button.new("runs-more").label("Load more").size("sm").variant("ghost").on_click((_, cx) => this.set(cx, { more: job.job })))),
      );
  }

  /** What the chosen run said, and the ways on from it. @param {JobRow} job @param {Read} v */
  output(job, v) {
    const report = this.report;
    const run = (this.runsFor === job.job ? this.runs : []).find((one) => one.run === this.run) ?? report?.run;
    const runId = /** @type {RunId} */ (run?.run ?? this.run);
    const sessions = run ? sessionsOf(run) : [];
    const files = (/** @type {"report" | "run_folder"} */ what) => (_, cx) =>
      this.act(cx, `job:${job.job}:${what}`, { type: "job.open", job: job.job, what }, () => what === "report" && this.close());
    const reportRun = report && !report.error ? report.run : undefined;
    return Card.new()
      .child(
        Row.new()
          .justify("between")
          .spacing("sm")
          .child(
            Row.new()
              .spacing("sm").flex_1().min_w_0().flex_wrap()
              .child(Text.new("Run output").weight("semibold"))
              .child(Text.new(runId).size("sm").mono().ink("muted").wrap())
              .when(reportRun?.status, (el) => el.child(StatusPill.new(...result(reportRun.status, reportRun.headline))))
              .when(reportRun?.turns, (el) => el.child(Text.new(`${plural(reportRun.turns, "turn")} · $${(reportRun.cost_usd ?? 0).toFixed(2)}`).size("sm").ink("muted"))),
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
              return way
                ? button.disabled(!may(v, way.type)).on_click((_, cx) => this.act(cx, `run-session:${runId}:${i}`, way, () => this.close()))
                : button.disabled(true).tooltip("That session is not in Deckhand any more.");
            }),
          )
          .child(
            Button.new("run-ask")
              .label("Ask Atlas")
              .disabled(!may(v, "job.follow_up") || this.busy.has(`follow-up:${job.job}:${runId}`))
              .on_click((_, cx) => this.followUp(cx, job, runId)),
          )
          // the core opens the files of the last run only
          .when(runId === job.last?.run, (el) =>
            el
              .child(Button.new("run-report").label("Open report").variant("ghost").disabled(!may(v, "job.open") || this.busy.has(`job:${job.job}:report`)).on_click(files("report")))
              .child(Button.new("run-folder").label("Show in Finder").variant("ghost").disabled(!may(v, "job.open") || this.busy.has(`job:${job.job}:run_folder`)).on_click(files("run_folder"))),
          ),
      )
      .when((run?.steps?.length ?? 0) > 1, (el) => el.child(Row.new().spacing("md").flex_wrap().children(run.steps.map((step, i) => this.went(step, i)))))
      .child(Divider.new())
      .child(report ? Text.new(report.error || report.text || "This run left no output.").ink(report.error ? "danger" : "primary").wrap() : Text.new("Loading its output…").ink("muted"))
      .when(report?.truncated, (el) => el.child(Text.new("This is the start of a longer report.").size("sm").ink("muted")));
  }

  /** How a step of a run ended, and what it took. @param {RunStep} step @param {number} i */
  went({ kind, name, status, seconds }, i) {
    const [tone, word] = status === undefined ? /** @type {const} */ (["neutral", "Not run"]) : result(status);
    const title = TITLES[kind === "follow_up" ? "follow-up" : kind] || kind;
    return Row.new().spacing("xs").flex_wrap().child(Text.new(`${i + 1} ${name || title}`).size("sm").wrap()).child(StatusPill.new(tone, word)).when(seconds > 0, (el) => el.child(Text.new(duration(seconds)).size("sm").ink("muted")));
  }

  /** @param {Read} v */
  ownerForm(v) {
    const job = this.reassigned;
    return FormModal.new(this.reassign, "Change owner")
      .description("Changing the owner moves the job to a different list. Its folder and run history stay the same.")
      .submit_label("Change owner")
      .submitting(this.reassigning)
      .submit_disabled(this.reassigning || !may(v, "job.set_owner"))
      .on_submit((cx) => {
        if (!job || this.reassigning || !canSend("job.set_owner")) return;
        const to = this.newOwner.value() ?? "none";
        /** @type {JobOwner} */
        const owner = to === "atlas" ? { kind: "atlas" } : to === "chats" ? { kind: "chats" } : to === "none" ? { kind: "nobody" } : { kind: "project", project: /** @type {ProjectId} */ (to) };
        this.reassigning = true;
        const gen = this.reassignGen;
        cx.notify();
        ask(
          cx,
          { type: "job.set_owner", job: job.job, owner },
          () => {
            if (this.reassignGen !== gen) return;
            this.reassigning = false;
            this.reassign.commit();
          },
          (why, ended) => {
            if (this.reassignGen === gen) this.reassigning = false;
            if (why) toast(why, ended.end === "unknown" ? "warning" : "danger");
          },
        );
      })
      .on_close((_, cx) => {
        this.reassigned = null;
        this.reassignGen++;
        this.reassigning = false;
        cx.notify();
      })
      .when(job, (el) => el.child(Stack.new().spacing("xs")
        .child(Text.new(job.name).weight("semibold").wrap())
        .child(Row.new().spacing("sm").flex_wrap().child(Text.new("Current owner").size("sm").ink("muted")).child(Text.new(owner(job)).size("sm").wrap()))))
      .child(Stack.new().spacing("xs").child(Text.new("New owner").weight("medium")).child(Select.new(this.newOwner).label("Owner").w_full()));
  }
}
