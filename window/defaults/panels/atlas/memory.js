// Memory: the notes that agents are told of, what was said in old chats, and how much of that can be searched.

import { Badge, Card, CodeEditor, CodeEditorState, Divider, Icon, Input, InputState, Row, ScrollArea, Section, SegmentedControl, Select, SelectState, Stack, StatusPill, Switch, Text } from "deckhand-ui";
import { command, store, toast } from "deckhand";
import { chooseFolder } from "../modals/folder.js";
import { harnessName, machineOf, may, send, shows } from "../modals/parts.js";
import { went, whyNot } from "../settings/model.js";
import { clash, entry, facts, line, listDetail, matches, moment, note, plural, press, sentence } from "./words.js";

/** @typedef {import("gpui-kit").Context | import("gpui-kit").AsyncContext} Context */
/** @typedef {import("../../lib/protocol.gen.js").MemoryHit} Hit */
/** @typedef {import("../../lib/protocol.gen.js").MemoryRef} Ref */
/** @template {"memory.search" | "memory.open"} T @typedef {import("../../lib/protocol.gen.js").Commands[T]["reply"]} Reply */
/** @typedef {Reply<"memory.search">} Hits */
/** @typedef {Reply<"memory.open">} Opened */
/** @typedef {import("../../lib/protocol.gen.js").NoteRow} NoteRow */
/** @typedef {import("../../lib/protocol.gen.js").NoteOwner} Owner */
/** @typedef {import("../../lib/protocol.gen.js").NoteReply} NoteReply */
/** What was asked last, and what is known by it: `reply` is the last answer to the same `key`. @template T @typedef {{ key: string, reply?: T, problem: string, code: string, asked: boolean }} Got */
/** A note's new text. `base`: the note that it is a new text of; `similar`: the text that was refused, since another note says nearly that. @typedef {{ base: string, field: import("deckhand-ui").CodeEditorState, similar: string }} Edit */

/** What a search can be kept to, by the core's names. */
const FOUND = [["", "everything"], ["chats", "conversations"], ["notes", "notes"], ["skills", "skills"]];
const HITS = 30;
/** What is searched for as long as the user says nothing: all notes, the newest first. */
const NOTES = JSON.stringify({ only: "notes" });
/** For how many days chats can be searched; 0 is for ever. */
const DAYS = [30, 90, 365, 0];

const actions = shows("actions");
/** @typedef {import("gpui-kit").Element | null | undefined | false | ""} Part */
/** What there is of these, beside each other. */
const side = (/** @type {Part[]} */ ...parts) => Row.new().spacing("sm").flex_wrap().children(parts.filter((one) => one));
/** One under the other, over the whole detail. */
const page = (/** @type {string} */ id, /** @type {Part[]} */ ...parts) => ScrollArea.new(id).child(Stack.new().inset("lg").spacing("lg").children(parts.filter((one) => one)));
/** Text the core took a secret out of: writing it back would lose what was there. */
const redacted = (/** @type {string} */ text) => text.includes("[REDACTED");
/** What stays the same of a thing while it is changed: a note's name has its revision behind it. @param {Pick<Hit, "open" | "kind">} hit */
const keyOf = ({ open, kind }) => (kind === "notes" ? open.split("#")[0] : open);
/** The projects of this machine, by name. */
const projects = () => Object.values(store.getState().views.projects ?? {}).filter((one) => !machineOf(one.project) && !one.temporary).sort((a, b) => a.name.localeCompare(b.name));
const projectName = (/** @type {string} */ id) => store.getState().views.projects?.[id]?.name ?? "A project that is not listed";

/** Whose a note is. @param {Owner} [owner] @param {string} [name] */
function ownerText(owner, name) {
  if (!owner || owner.kind === "unknown") return "Owner unknown";
  return owner.kind === "everyone" ? "Every project" : name || (owner.kind === "project" ? projectName(owner.project) : owner.folder);
}

export class Memory {
  /** @param {import("./main.js").default} atlas */
  constructor(atlas, cx) {
    this.atlas = atlas;
    /** What is read, and nothing for the page about the memory itself. @type {Hit | null} */
    this.hit = null;
    /** @type {Got<Hits> | null} */
    this.notes = null;
    /** What was searched for: its `key` is that, as JSON. @type {Got<Hits> | null} */
    this.found = null;
    /** What `hit` says in full. @type {Got<Opened> | null} */
    this.opened = null;
    /** By the note's id. One that is left stays until it is saved or cancelled. @type {Map<string, Edit>} */
    this.edits = new Map();
    /** The new note that was refused, since another says nearly that. @type {{ text: string, value: string, owner: Owner } | null} */
    this.similar = null;
    /** The last change, for its undo. @type {{ text: string, change: import("../../lib/protocol.gen.js").ChangeId } | null} */
    this.done = null;

    this.showDetail = false;
    this.search = InputState.new("Search memory");
    this.search.on("change", (_, cx) => cx.notify());
    this.search.on("submit", (_, cx) => this.find(cx));
    this.within = SelectState.new(FOUND.map(([value]) => value), FOUND.map(([, scope]) => `Search ${scope}`), "");
    this.project = SelectState.new([""], ["Every project"], "");
    this.harness = SelectState.new([""], ["Every harness"], "");
    this.remember = InputState.new("Remember…");
    this.remember.on("change", (_, cx) => cx.notify());
    this.owner = SelectState.new(["everyone"], ["Every project"], "everyone");
    this.to = SelectState.new([""], ["Move to…"], "");
    this.offer();
  }

  hidden() {
    if (this.hit?.kind !== "notes") this.hit = null;
    this.opened = null;
  }

  /** The projects and harnesses there are to choose from now. */
  offer() {
    const named = projects().map(({ project, name }) => ({ value: project, label: name }));
    const owners = [{ value: "everyone", label: "Every project" }, ...named, { value: "folder", label: "A folder…" }];
    this.project.set_options([{ value: "", label: "Every project" }, ...named]);
    this.harness.set_options([{ value: "", label: "Every harness" }, ...(store.getState().views.tools?.harnesses ?? []).map(({ harness, name }) => ({ value: harness, label: name }))]);
    this.owner.set_options(owners);
    this.to.set_options([{ value: "", label: "Move to…" }, ...owners]);
  }

  // ---- what it asks ----

  /** Asks the core, and keeps the answer in `name`: only the one to the last question, and one that can't be read leaves the one before. @template {"memory.search" | "memory.open"} T @param {Context} cx @param {"notes" | "found" | "opened"} name @param {string} key @param {import("../../lib/store.js").PanelCommand<T>} request @param {(reply: Reply<T>, before?: Reply<T>) => Reply<T>} [join] */
  ask(cx, name, key, request, join = (reply) => reply) {
    if (!may(actions(store.getState()), request.type)) return;
    const got = { key, reply: /** @type {Reply<T> | undefined} */ (this[name]?.key === key ? this[name].reply : undefined), problem: "", code: "", asked: true };
    Object.assign(this, { [name]: got });
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await command(request);
      if (this[name] !== got) return;
      const reply = ended.end === "ok" ? join(ended.reply, got.reply) : got.reply;
      Object.assign(this, { [name]: { key, reply, problem: whyNot(ended), code: ended.end === "refused" ? ended.refusal.code : "", asked: false } });
      cx.notify();
    });
  }

  /** What there is to see, again, as far as it was read. */
  read(cx) {
    this.offer();
    this.list(cx, "notes", NOTES);
    if (this.found) this.list(cx, "found", this.found.key);
    if (this.hit?.kind === "notes") this.open(cx, this.hit.open);
  }

  /** @param {Context} cx @param {"notes" | "found"} name @param {string} key what is searched for, as JSON @param {string} [after] where the page after what is there begins */
  list(cx, name, key, after) {
    const had = this[name]?.key === key ? (this[name].reply?.hits.length ?? 0) : 0;
    /** @type {(more: Hits, before?: Hits) => Hits} */
    const join = (more, before) => ({ ...more, hits: [...before.hits, ...more.hits] });
    /** @type {import("../../lib/store.js").PanelCommand<"memory.search">} */
    const request = { type: "memory.search", ...JSON.parse(key), limit: after ? HITS : Math.max(HITS, had), ...(after && { after }) };
    this.ask(cx, name, key, request, after ? join : undefined);
  }

  /** What is searched for as it stands now, as JSON: "{}" for nothing. */
  filters() {
    const given = { words: this.search.value().trim(), only: this.within.value(), project: this.project.value(), harness: this.harness.value() };
    return JSON.stringify(Object.fromEntries(Object.entries(given).filter(([, value]) => value)));
  }

  /** Searches what every session said, not only the notes. */
  find(cx) {
    const key = this.filters();
    if (this.hit?.kind !== "notes" && this.found?.key !== key) Object.assign(this, { hit: null, opened: null });
    if (key === "{}") this.found = null;
    else this.list(cx, "found", key);
    cx.notify();
  }

  /** Another filter is searched for at once, but not with words that nobody has searched for yet. */
  narrow(cx) {
    if (this.hit?.kind !== "notes") Object.assign(this, { hit: null, opened: null });
    const { words } = JSON.parse(this.filters());
    if (!words || (this.found && JSON.parse(this.found.key).words === words)) this.find(cx);
    else cx.notify();
  }

  clear(cx) {
    this.found = null;
    if (this.hit?.kind !== "notes") Object.assign(this, { hit: null, opened: null });
    for (const one of [this.search, this.within, this.project, this.harness]) one.set_value("");
    cx.notify();
  }

  /** @param {Context} cx @param {Hit | null} hit */
  pick(cx, hit) {
    Object.assign(this, { hit, opened: null, showDetail: true });
    this.to.set_value("");
    if (hit?.kind === "notes") this.open(cx, hit.open);
    cx.notify();
  }

  /** @param {Context} cx @param {Ref} what @param {string} [after] where the page after what is there begins */
  open(cx, what, after) {
    /** @type {(more: Opened, before?: Opened) => Opened} */
    const join = (more, before) => ({ ...more, text: `${before.text}\n${more.text}`, turns: [...(before.turns ?? []), ...(more.turns ?? [])] });
    this.ask(cx, "opened", keyOf(this.hit), { type: "memory.open", what, ...(after && { after }) }, after ? join : undefined);
  }

  // ---- what it changes ----

  /** A note is like this now. (What was asked of it before that doesn't count any more.) @param {Context} cx @param {NoteReply} reply @param {string} text @param {Partial<NoteRow>} [now] */
  changed(cx, { note, owner, change }, text, now) {
    if (change) this.done = { text, change };
    const { hit, opened } = this;
    if (hit?.kind !== "notes" || keyOf(hit) !== note.split("#")[0] || !opened?.reply?.note) return;
    const row = { ...opened.reply.note, ...now, note, owner };
    this.opened = { ...opened, reply: { ...opened.reply, note: row } };
    this.open(cx, note);
  }

  /** Saves a note, and hears also why it wasn't. @param {Context} cx @param {string} key @param {import("../../lib/store.js").PanelCommand<"memory.note">} request @param {(ended: import("../../lib/store.js").Ended<"memory.note">, cx: Context) => void} heard */
  write(cx, key, request, heard) {
    const { sending } = this.atlas;
    if (sending.has(key) || !may(actions(store.getState()), request.type)) return;
    sending.add(key);
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await send(request);
      sending.delete(key);
      heard(ended, cx);
      cx.notify();
    });
  }

  /** Whose something is to be, by what is chosen. A folder is chosen in the Mac's own window first. @param {Context} cx @param {string} value @param {(cx: Context, owner: Owner) => void} then */
  whose(cx, value, then) {
    if (value === "folder") chooseFolder(cx, (folder, cx) => then(cx, { kind: "folder", folder }));
    else then(cx, value === "everyone" ? { kind: "everyone" } : { kind: "project", project: /** @type {import("../../lib/protocol.gen.js").ProjectId} */ (value) });
  }

  /** Valid chosen owner value right now: never falls back to "everyone" when a selected project disappears. */
  validOwner() {
    const value = this.owner.value();
    if (!value) return "";
    if (value === "everyone" || value === "folder") return value;
    return projects().some((one) => one.project === value) ? value : "";
  }

  /** `both`: also if another note says nearly the same. */
  add(cx, both = false) {
    const text = this.remember.value().trim();
    const value = this.validOwner();
    if (!text || !value) return;
    this.whose(cx, value, (cx, owner) => {
      const same = Boolean(both && this.similar && this.similar.text === text && this.similar.value === value && JSON.stringify(this.similar.owner) === JSON.stringify(owner));
      this.write(cx, "memory-remember", { type: "memory.note", text, owner, ...(same && { keep_both: true }) }, (ended, cx) => {
        this.similar = ended.end === "refused" && ended.refusal.code === "similar_exists" ? { text, value, owner } : null;
        if (!went(ended)) return;
        if (this.remember.value().trim() === text) this.remember.set_value("");
        if (ended.end === "ok") this.changed(cx, ended.reply, "Remembered.");
      });
    });
  }

  /** @param {Context} cx @param {string} id @param {NoteRow} row */
  edit(cx, id, row) {
    const field = CodeEditorState.new("markdown", "What to remember", row.text);
    field.on("change", (_, cx) => cx.notify());
    this.edits.set(id, { base: row.note, field, similar: "" });
    cx.notify();
  }

  /** @param {Context} cx @param {string} id @param {NoteRow} row what is replaced: the user sees it */
  save(cx, id, row, both = false) {
    const edit = this.edits.get(id);
    const text = edit.field.value();
    this.write(cx, `save-${id}`, { type: "memory.note", text, replace: row.note, ...(both && { keep_both: true }) }, (ended, cx) => {
      const code = ended.end === "refused" ? ended.refusal.code : "";
      const isIts = this.edits.get(id) === edit; // or else another edit of it began: that is not this answer's
      if (isIts) edit.similar = code === "similar_exists" ? JSON.stringify([text, row.note]) : "";
      if (ended.end === "ok") {
        this.changed(cx, ended.reply, "Saved.", { text });
        if (isIts) edit.base = ended.reply.note; // typed on meanwhile: the rest is an edit of what was saved
      }
      if (isIts && went(ended) && edit.field.value() === text) this.leave(cx, id);
      if (code === "stale" && this.hit && keyOf(this.hit) === id) this.open(cx, this.hit.open);
    });
  }

  leave(cx, id) {
    this.edits.get(id).field.release();
    this.edits.delete(id);
    cx.notify();
  }

  // ---- drawing ----

  render() {
    const key = this.filters();
    const asked = key !== "{}" && this.found?.key === key;
    const got = asked ? this.found : this.notes;
    const hits = (got?.reply?.hits ?? []).filter((one) => asked || matches(this.search.value(), one.title, one.snippet, ownerText(one.owner, one.owner_name)));
    const chosen = this.hit && keyOf(this.hit);
    const after = got?.reply?.after;
    const part = (/** @type {import("gpui-kit").Element} */ child) => Row.new().inset("sm").child(child);
    const filter = (/** @type {import("deckhand-ui").SelectState} */ state, /** @type {string} */ label) => Select.new(state).label(label).size("sm").on_change((_, cx) => this.narrow(cx));

    const scope = FOUND.find(([value]) => value === this.within.value())?.[1] ?? "everything";
    /** @type {import("gpui-kit").Element[]} */
    const filters = [filter(this.within, "Search in"), filter(this.project, "Project"), filter(this.harness, "Harness")];
    if (key !== "{}") filters.push(press("memory-clear", "Clear filters", (cx) => this.clear(cx)).size("sm").variant("ghost"));
    const rows = [entry("About Atlas’s memory", !chosen, (cx) => this.pick(cx, null), note("The switch, a new note, the index"))];
    if (asked) rows.push(part(note(this.foundText(scope))));
    for (const hit of hits) rows.push(this.row(hit, keyOf(hit) === chosen));
    if (got?.problem) rows.push(part(line(`Could not be read: ${got.problem}`, "danger")));
    else if (!asked && hits.length === 0) rows.push(part(note(!got?.reply ? "Not read yet" : this.search.value().trim() ? "No note matches." : "No notes yet.")));
    if (after) rows.push(part(press("memory-more", asked ? "Load more results" : "Load more notes", (cx) => this.list(cx, asked ? "found" : "notes", got.key, after)).size("sm").disabled(got.asked || !this.atlas.can("memory.search"))));
    if (key !== "{}" && !asked) rows.push(part(press("memory-find", `Search ${scope}`, (cx) => this.find(cx)).icon("search").size("sm").disabled(!this.atlas.can("memory.search"))));
    const shell = listDetail(this, {
      id: "memory", title: asked ? "Results" : "Notes", count: hits.length, width: 340, min: 280, max: 520, filters, rows,
      back: "Back to memory", selected: true, detail: () => !this.hit ? this.about() : this.hit.kind === "notes" ? this.note(this.hit) : this.text(this.hit),
    });
    return Stack.new()
      .size_full()
      .spacing("none")
      .when(this.done, (el) => el.child(this.undo(this.done)))
      .child(Stack.new().flex_1().min_h_0().child(shell));
  }

  foundText(scope) {
    const { reply, problem } = this.found;
    if (!reply) return problem ? "Nothing was searched." : "Searching…";
    const { hits, after, nowhere = [], indexed } = reply;
    const many = `${hits.length}${after ? "+" : ""} ${hits.length === 1 && !after ? "result" : "results"} in ${scope === "everything" ? "all sources" : scope}`;
    return [indexed === undefined ? many : `${many}, still indexing: ${Math.floor(indexed / 10)} % is searched`, nowhere.length > 0 && `Found nowhere: ${nowhere.join(", ")}`].filter(Boolean).join(" · ");
  }

  undo(done) {
    const over = () => void (this.done === done && (this.done = null));
    const undo = this.atlas.act("memory-undo", "Undo", { type: "ledger.undo", what: { kind: "change", change: done.change } }, (reply) => (clash(reply), over()));
    const ok = press("memory-done", "OK", (cx) => (over(), cx.notify()));
    return Row.new().inset("lg", "sm").justify("between").flex_wrap().child(line(done.text)).child(side(undo.icon("undo-2").size("sm"), ok.size("sm").variant("ghost")));
  }

  /** @param {Hit} hit */
  words(hit) {
    if (hit.kind === "notes") return [ownerText(hit.owner, hit.owner_name), moment(hit.date)];
    return [sentence(hit.kind.slice(0, -1)), hit.harness && harnessName(this.atlas.views, hit.harness), hit.project && projectName(hit.project), hit.turns && plural(hit.turns, "turn"), hit.failed_calls && plural(hit.failed_calls, "failed call"), moment(hit.date)];
  }

  /** @param {Hit} hit */
  row(hit, selected) {
    return entry(
      hit.title || sentence(hit.kind),
      selected,
      (cx) => this.pick(cx, hit),
      note(hit.snippet.slice(0, 120)),
      Row.new()
        .spacing("xs")
        .child(Text.new(this.words(hit).filter(Boolean).join(" · ")).size("sm").ink("muted").flex_1().min_w_0())
        .when(hit.pinned, (el) => el.child(Icon.new("pin").size("sm").ink("muted")))
        .when(hit.locked, (el) => el.child(Icon.new("lock").size("sm").ink("muted"))),
    );
  }

  /** @param {Hit} hit */
  note(hit) {
    const { reply, problem, code } = this.opened ?? {};
    const [id, row, isGone] = [keyOf(hit), reply?.note, code === "not_found"];
    const why = problem && line(isGone ? "This note is not there any more." : `Could not be read: ${problem}`, "danger");
    const edit = this.edits.get(id);
    if (!row) {
      return page(
        `memory-note-${id}`,
        Text.new(hit.snippet).wrap(),
        why || note("Not read yet"),
        ...(edit ? [CodeEditor.new(edit.field).label("Draft").height(this.atlas.compact ? 188 : 260), side(press("note-cancel", "Discard draft", (cx) => this.leave(cx, id)))] : []),
      );
    }
    const secret = redacted(row.text);
    const owner = ownerText(row.owner, row.owner_name);
    const said = (/** @type {import("../../lib/protocol.gen.js").ConversationId} */ chat, /** @type {number} */ i) =>
      press(`note-chat-${i}`, "Read where it was said", (cx) => {
        this.pick(cx, { open: chat, kind: "chats", title: "Where it was said", snippet: "", date: row.date });
        this.open(cx, chat);
      }).size("sm").disabled(!this.atlas.can("memory.open"));
    return page(
      `memory-note-${id}`,
      side(Badge.new(owner), row.pinned && StatusPill.new("accent", "Pinned"), row.locked && StatusPill.new("neutral", "Locked")),
      why,
      row.owner.kind === "unknown" && line("Nobody knows whose note this is, so only you and Atlas see it. Move it to say whose it is.", "warning"),
      secret && line("A secret was taken out of what is shown, so it cannot be edited here.", "warning"),
      ...(edit ? this.editing(id, row, edit, isGone || secret) : [Text.new(row.text).wrap(), this.acts(id, row, isGone, secret)]),
      Card.new().children(facts([["Owner", owner], ["Date", moment(row.date)], ["Written by", row.author.kind.startsWith("user") ? "You" : sentence(row.author.kind)], ["Answers the error", row.error], ["Note", row.note]])),
      side(...(row.chats ?? []).map(said)).flex_wrap(),
    );
  }

  /** @param {string} id @param {NoteRow} row @param {Edit} edit @param {boolean} fixed */
  editing(id, row, edit, fixed) {
    const text = edit.field.value();
    const stale = edit.base !== row.note;
    const off = fixed || !text.trim() || redacted(text) || this.atlas.sending.has(`save-${id}`) || !this.atlas.can("memory.note");
    return [
      CodeEditor.new(edit.field).label("Note").height(this.atlas.compact ? 188 : 260),
      ...(stale ? [line("The note changed since you began. This is what it says now:", "warning"), Text.new(row.text).wrap()] : []),
      side(
        press("note-save", stale ? "Save over it" : "Save", (cx) => this.save(cx, id, row)).variant("primary").disabled(off),
        text && edit.similar === JSON.stringify([text, row.note]) && press("note-both", "Keep both", (cx) => this.save(cx, id, row, true)).disabled(off),
        press("note-cancel", "Cancel", (cx) => this.leave(cx, id)),
      ),
    ];
  }

  /** @param {string} id @param {NoteRow} row */
  acts(id, row, isGone, secret) {
    const { note, pinned, locked } = row;
    const to = this.to.value();
    const now = row.owner.kind === "project" ? row.owner.project : row.owner.kind === "everyone" ? "everyone" : "";
    /** @template {"memory.pin" | "memory.lock" | "memory.forget"} T @param {string} key @param {string} label @param {import("../../lib/store.js").PanelCommand<T>} request @param {(reply: import("../../lib/protocol.gen.js").Commands[T]["reply"], cx: Context) => void} done */
    const act = (key, label, request, done) => {
      const button = this.atlas.act(`note-${key}`, label, request, done, `${key}-${id}`);
      return isGone ? button.disabled(true) : button;
    };
    const move = (cx) => this.whose(cx, to, (cx, owner) => this.atlas.send(/** @type {import("gpui-kit").Context} */ (cx), { type: "memory.move", note, owner }, `move-${id}`, (reply, cx) => this.changed(cx, reply, "Moved.", { owner_name: undefined })));
    return side(
      press("note-edit", "Edit", (cx) => this.edit(cx, id, row)).icon("pencil").disabled(isGone || secret || !this.atlas.can("memory.note")),
      act("pin", pinned ? "Unpin" : "Pin", { type: "memory.pin", note, pinned: !pinned }, (reply, cx) => this.changed(cx, reply, pinned ? "Unpinned." : "Pinned.", { pinned: !pinned })).icon(pinned ? "pin-off" : "pin").tooltip("Its agents read a pinned note at every start"),
      act("lock", locked ? "Unlock" : "Lock", { type: "memory.lock", note, locked: !locked }, (reply, cx) => this.changed(cx, reply, locked ? "Unlocked." : "Locked.", { locked: !locked })).icon(locked ? "lock-open" : "lock").tooltip("No agent changes or removes a locked note"),
      Select.new(this.to).label("Move to").on_change((_, cx) => cx.notify()),
      press("note-move", "Move", move).disabled(isGone || !to || to === now || this.atlas.sending.has(`move-${id}`) || !this.atlas.can("memory.move")),
      act("forget", "Forget", { type: "memory.forget", what: note }, (reply) => this.forgotten(id, reply)).variant("ghost"),
    ).flex_wrap();
  }

  /** @param {string} id @param {import("../../lib/protocol.gen.js").ForgetReply} reply */
  forgotten(id, { change, still_in = [], also = [] }) {
    toast("Forgotten. The Audit Log can undo it.");
    const stays = [still_in.length > 0 && `${plural(still_in.length, "chat")} where it was said`, also.length > 0 && `${plural(also.length, "other note")} that ${also.length === 1 ? "says" : "say"} the same`].filter(Boolean);
    this.done = { change, text: stays.length > 0 ? `Forgotten. What stays: ${stays.join(", ")}.` : "Forgotten." };
    if (this.hit && keyOf(this.hit) === id) Object.assign(this, { hit: null, opened: null });
  }

  /** A chat, some of its turns, or a skill. @param {Hit} hit */
  text(hit) {
    const { reply, problem, asked } = this.opened ?? {};
    const chat = hit.kind === "chats" ? hit.open.split("#")[0] : "";
    const off = Boolean(asked) || !this.atlas.can("memory.open");
    const open = (/** @type {string} */ id, /** @type {string} */ label, /** @type {string} */ what, /** @type {string} */ after) => press(id, label, (cx) => this.open(cx, /** @type {Ref} */ (what), after)).size("sm").disabled(off);
    const turns = (reply?.turns ?? []).map(({ turn, speaker, first_line }) => side(open(`hit-turn-${turn}`, String(turn), `${chat}#${turn}-${turn}`, "").variant("ghost"), Text.new(`${sentence(speaker)}: ${first_line}`).wrap().flex_1().min_w_0()));
    return page(
      `memory-hit-${keyOf(hit)}`,
      Text.new(reply?.title || hit.title || sentence(hit.kind)).size("lg").weight("semibold").wrap(),
      Text.new(reply ? reply.text : hit.snippet).wrap(),
      problem && line(`Could not be read: ${problem}`, "danger"),
      ...turns,
      side(!reply && open("hit-open", "Read around it", hit.open, ""), reply?.after && open("hit-more", "Read on", reply.what, reply.after), chat && reply && reply.what !== chat && open("hit-all", "The whole chat", chat, "")),
      Card.new().children(facts([["Kind", sentence(hit.kind)], ["Harness", hit.harness && harnessName(this.atlas.views, hit.harness)], ["Project", hit.project && projectName(hit.project)], ["Date", moment(hit.date)]])),
    );
  }

  about() {
    const { settings, atlas } = this.atlas.views;
    const isIndexing = atlas?.memory_indexing;
    const words = this.remember.value().trim();
    const ownerValue = this.validOwner();
    const off = !words || !ownerValue || this.atlas.sending.has("memory-remember") || !this.atlas.can("memory.note");
    const days = settings ? [...new Set([...DAYS, settings.memory_days])] : [];
    const rebuild = (/** @type {string} */ id, /** @type {string} */ label, /** @type {boolean} */ from_scratch) => {
      const button = this.atlas.act(id, label, { type: "memory.rebuild", ...(from_scratch && { from_scratch }) }).size("sm");
      return isIndexing ? button.disabled(true) : button;
    };
    return page(
      "memory-about",
      Card.new()
        .child(this.toggle("memory-learns", "Agent memory", settings?.memory_on, "memory.set_enabled", (on) => ({ type: "memory.set_enabled", on }), (_, cx) => this.read(cx)))
        .child(note(!settings ? "Not read yet" : settings.memory_on ? "Agents read notes and old chats, and save what the next one needs." : "Agents have no memory while this is off.")),
      Section.new("New note").child(
        side(
          Stack.new().flex_1().flex_basis(180).min_w_0().child(Input.new(this.remember).label("New note")),
          Select.new(this.owner).label("For whom").on_change((_, cx) => cx.notify()),
          press("memory-remember", "Remember", (cx) => this.add(cx)).variant("primary").disabled(off),
          words && this.similar?.text === words && this.similar.value === ownerValue && press("memory-both", "Keep both", (cx) => this.add(cx, true)).disabled(off),
        ),
      ),
      Section.new("Index")
        .child(note(settings ? "Conversations that can be searched. Older ones stay in the lists." : "Not read yet"))
        .when(settings, (el) => el.child(SegmentedControl.new("memory-days", days.map((one) => (one ? plural(one, "day") : "Forever"))).index(days.indexOf(settings.memory_days)).on_select((at, cx) => this.atlas.send(cx, { type: "memory.set_retention", days: days[at] }, "memory-days"))))
        .child(
          side(
            !atlas ? StatusPill.new("neutral", "Not read yet") : isIndexing ? StatusPill.new("accent", "Indexing") : StatusPill.new("success", "Up to date"),
            rebuild("memory-rebuild", "Rebuild index", false),
            rebuild("memory-rebuild-all", "Rebuild from scratch", true).variant("ghost").tooltip("Leaves nothing of the old index: also not what is too old or was deleted"),
          ),
        ),
      Divider.new(),
      this.links(settings?.memory_links),
    );
  }

  /** A switch of the core's. @param {string} id @param {string} label @param {boolean | undefined} on @param {import("../../lib/store.js").PanelCommandName} type @param {(on: boolean) => import("../../lib/store.js").PanelCommand} make @param {(reply: object, cx: import("gpui-kit").Context) => void} [done] */
  toggle(id, label, on, type, make, done) {
    return Switch.new(id).label(label).checked(on === true).disabled(on === undefined || this.atlas.sending.has(id) || !this.atlas.can(type)).on_change((on, cx) => this.atlas.send(cx, make(on), id, done));
  }

  /** The projects whose memory is read together with that of the project on screen. @param {readonly import("../../lib/protocol.gen.js").MemoryLink[]} [links] */
  links(links) {
    const all = projects();
    const here = all.find((one) => one.project === store.getState().views.desk?.project);
    const others = here && links ? all.filter((one) => one !== here) : [];
    const about = !here ? "Open a session of a project to link its memory with others." : !links ? "Not read yet" : others.length > 0 ? "Each reads the notes and chats of the other. Links are not passed on." : "There is no other project here.";
    const isOn = (/** @type {import("../../lib/protocol.gen.js").ProjectId} */ other) => links.some((one) => [one.project, one.other].includes(here.project) && [one.project, one.other].includes(other));
    return Section.new(here ? `Memory linked with ${here.name}` : "Linked memory")
      .child(note(about))
      .children(others.map(({ project, name }) => this.toggle(`memory-link-${project}`, name, isOn(project), "memory.link_projects", (linked) => ({ type: "memory.link_projects", project: here.project, other: project, linked }))));
  }
}
