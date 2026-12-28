// Memory: the notes Atlas keeps, the conversations it can search, and the timelines it writes.

import { Badge, Card, CodeEditor, CodeEditorState, Divider, Icon, Input, InputState, Row, ScrollArea, Section, SegmentedControl, Select, SelectState, Stack, StatusPill, Switch, Text } from "deckhand-ui";
import { store, toast, watch } from "deckhand";
import { ask } from "./ask.js";
import { entry, facts, line, listDetail, matches, note, plural, press, sentence } from "./words.js";

const TIERS = ["all", "loaded", "recall"];
const KINDS = ["all", "user", "memory", "fact", "preference", "lesson", "project"];
/** What a search can be kept to, by the core's names: what was found has other kinds than a note. */
const FOUND = [["", "everything"], ["transcript", "conversations"], ["memory", "notes"], ["skill", "skills"], ["timeline", "timelines"]];
const ABOUT = "about";
const HITS = 30;

/** Text the core took a secret out of: writing it back would lose what was there. */
const redacted = (text) => text.includes("[REDACTED");
const bodyOf = (one) => one.body ?? one.text ?? "";

export class Memory {
  constructor(atlas, cx) {
    this.atlas = atlas;
    this.state = watch((s) => s.atlas.memory);
    this.indexing = watch((s) => s.atlas.memory_indexing === true);
    this.chosen = ABOUT;
    this.showDetail = false;

    this.search = InputState.new("Search memory");
    this.search.on("change", (_, cx) => cx.notify());
    this.search.on("submit", (_, cx) => this.find(cx));
    this.tier = 0;
    this.kind = SelectState.new(KINDS, ["Every kind", ...KINDS.slice(1).map(sentence)], "all");
    this.within = SelectState.new(FOUND.map(([value]) => value), FOUND.map(([, scope]) => `Search ${scope}`), "");

    this.pages = []; // of notes, after the ones the core shows by itself
    this.next = null; // where the page after those starts
    this.reads = 0; // of the times `pages` was begun again: an answer from before is of old ones
    this.asked = null; // {query, kind} that `found` answers
    this.finds = 0; // of the searches, the last one
    this.found = null;
    this.around = null; // {id, content} of the hit that is read

    this.remember = InputState.new("Remember…");
    this.remember.on("change", (_, cx) => cx.notify());
    this.text = CodeEditorState.new("markdown", "What to remember");
    this.text.on("change", (_, cx) => cx.notify());
    this.edited = null; // {id, version, text} as the edit began
    this.timeline = null; // what memory_timeline said last
    this.view = {}; // and what it was asked
  }

  shown() {}

  hidden() {}

  // ---- what it asks ----

  /** Searches what every session said, not only the notes. */
  find(cx) {
    const query = this.search.value().trim();
    if (!query) return;
    const kind = this.within.value();
    Object.assign(this, { asked: { query, kind }, found: null });
    const turn = ++this.finds;
    ask(
      cx,
      { type: "memory_search", query, limit: HITS, ...(kind && { kind }) },
      (found) => {
        if (turn === this.finds) this.found = found;
      },
      (why) => {
        if (turn !== this.finds) return;
        this.asked = null;
        this.atlas.refused(why);
      },
    );
    cx.notify();
  }

  curate(cx, op, one, to) {
    ask(cx, { type: "memory_curate", op, id: one.id, version: one.version, ...(to && { to }) }, () => {
      this.fresh();
      if (op === "forget") toast("Forgotten. The Audit Log can undo it.");
    });
  }

  /** After a change the pages that were read are old: the core sends the first one again. */
  fresh() {
    Object.assign(this, { pages: [], next: null, reads: this.reads + 1 });
  }

  more(cx, after) {
    const turn = ++this.reads;
    ask(cx, { type: "memory_list", after }, (page) => void (turn === this.reads && Object.assign(this, { pages: [...this.pages, ...(page.items ?? [])], next: page })));
  }

  edit(cx, one) {
    this.edited = { id: one.id, version: one.version, text: bodyOf(one) };
    this.text.set_value(bodyOf(one));
    cx.notify();
  }

  save(cx) {
    const { edited } = this;
    const { id, version } = edited;
    const text = this.text.value();
    ask(cx, { type: "memory_write", op: "update", id, version, text }, (said) => {
      this.fresh();
      if (this.edited !== edited) return; // another edit began: it is not this answer's
      // typed on meanwhile: the rest is an edit of what was saved
      this.edited = this.text.value() === text ? null : { id, version: said.version ?? version, text };
    });
  }

  look(cx, view) {
    const asked = { ...view }; // the same one can be asked for twice
    this.view = asked;
    ask(cx, { type: "memory_timeline", ...view }, (said) => void (this.view === asked && (this.timeline = said)));
  }

  // ---- drawing ----

  notes() {
    const { recent = [] } = this.state.value ?? {};
    const all = new Map([...this.pages, ...recent].map((one) => [one.id, one]));
    const kind = this.kind.value() ?? "all";
    return [...all.values()].filter((one) => (this.tier === 0 || one.tier === TIERS[this.tier]) && (kind === "all" || one.kind === kind) && matches(this.search.value(), one.title, one.preview, one.kind, bodyOf(one), one.project, one.source));
  }

  render() {
    const state = this.state.value ?? {};
    const notes = this.notes();
    const query = this.search.value().trim();
    const asked = query !== "" && this.asked?.query === query && this.asked.kind === this.within.value();
    const hits = asked ? (this.found?.hits ?? []) : [];
    const chosen = notes.find((one) => one.id === this.chosen) ?? hits.find((one) => one.id === this.chosen);
    const cursor = this.next ?? state;
    const choose = (id) => (cx) => ((this.chosen = id), (this.showDetail = true), cx.notify());
    const filtered = query || this.tier > 0 || (this.kind.value() ?? "all") !== "all";

    const scope = FOUND.find(([value]) => value === this.within.value())?.[1] ?? "everything";
    /** @type {import("gpui-kit").Element[]} */
    const filters = [
      SegmentedControl.new("memory-tier", TIERS.map(sentence)).index(this.tier).on_select((tier, cx) => ((this.tier = tier), cx.notify())),
      Select.new(this.kind).label("Kind").size("sm").on_change((_, cx) => cx.notify()),
    ];
    if (query) filters.push(Select.new(this.within).label("Search in").size("sm").on_change((_, cx) => (this.asked?.query === query ? this.find(cx) : cx.notify())));
    if (filtered) filters.push(press("memory-clear", "Clear filters", (cx) => this.clear(cx)).size("sm").variant("ghost"));
    const rows = [entry("About Atlas’s memory", !chosen, choose(ABOUT), note("Switches, a new note, timelines"))];
    for (const one of notes) rows.push(this.row(one, one === chosen, choose(one.id)));
    if (notes.length === 0) rows.push(Row.new().inset("sm").child(note(filtered ? "No note matches." : "No notes yet.")));
    if (cursor.has_more && cursor.next_cursor) rows.push(Row.new().inset("sm").child(press("memory-more", "Load more notes", (cx) => this.more(cx, cursor.next_cursor)).size("sm")));
    if (query && !asked) rows.push(Row.new().inset("sm").child(press("memory-find", `Search ${scope}`, (cx) => this.find(cx)).icon("search").size("sm")));
    if (asked) {
      rows.push(Row.new().inset("sm").child(note(this.found ? `${plural(this.found.total ?? hits.length, "result")} in ${scope === "everything" ? "all sources" : scope}${this.found.partial || this.found.indexing ? ", still indexing" : ""}` : "Searching…")));
      for (const hit of hits) rows.push(entry(hit.title || sentence(hit.kind), hit === chosen, choose(hit.id), note(hit.excerpt.slice(0, 120)), note([sentence(hit.kind), hit.harness, hit.project, hit.date].filter(Boolean).join(" · "))));
    }
    return listDetail(this, {
      id: "memory", title: "Notes", count: notes.length, width: 340, min: 280, max: 520, filters, rows, back: "Back to memory",
      selected: chosen?.id ?? ABOUT,
      detail: () => !chosen ? this.about(state) : chosen.excerpt === undefined ? this.detail(chosen) : this.hit(chosen),
    });
  }

  clear(cx) {
    Object.assign(this, { asked: null, found: null, finds: this.finds + 1 }); // a search on its way is of what is cleared
    this.search.set_value("");
    this.kind.set_value("all");
    this.within.set_value("");
    this.tier = 0;
    cx.notify();
  }

  row(one, selected, choose) {
    return entry(
      one.title || one.preview || one.id,
      selected,
      choose,
      Row.new()
        .spacing("xs")
        .child(Badge.new(sentence(one.tier)).tone(one.tier === "loaded" ? "accent" : "neutral"))
        .child(Text.new([sentence(one.kind), one.project || "Every project"].join(" · ")).size("sm").ink("muted").flex_1().min_w_0())
        .when(one.locked, (el) => el.child(Icon.new("star-fill").size("sm").ink("muted"))),
    );
  }

  detail(one) {
    const { id } = one;
    const body = bodyOf(one);
    const secret = redacted(body);
    const editing = this.edited?.id === id;
    const fixed = !!(one.locked || one.archived);
    const text = this.text.value();
    const stale = editing && this.edited.version !== one.version;
    const act = (key, label, op, to) => press(`note-${key}`, label, (cx) => this.curate(cx, op, one, to));
    return ScrollArea.new(`memory-note-${id}`).child(
      Stack.new()
        .inset("lg")
        .spacing("lg")
        .child(
          Row.new()
            .justify("between")
            .flex_wrap()
            .align("start")
            .child(
              Row.new()
                .spacing("sm")
                .child(Badge.new(sentence(one.tier)).tone(one.tier === "loaded" ? "accent" : "neutral"))
                .child(Badge.new(sentence(one.kind)))
                .when(one.archived, (el) => el.child(StatusPill.new("neutral", "Archived"))),
            )
            .child(act("lock", one.locked ? "Unpin" : "Pin", one.locked ? "unlock" : "lock").icon(one.locked ? "star-off" : "star").tooltip("A pinned note is locked: nobody changes or removes it").disabled(!!one.archived)),
        )
        .child(editing ? CodeEditor.new(this.text).label("Note").height(this.atlas.compact ? 188 : 260) : Text.new(body || one.preview || "").wrap())
        .when(secret, (el) => el.child(line("A secret was taken out of what is shown. Edit the note in its file.", "warning")))
        .when(stale, (el) => el.child(line("The note changed since you began. Cancel to see it as it is now.", "warning")))
        .child(
          editing
            ? Row.new()
                .spacing("sm")
                .child(press("note-save", "Save", (cx) => this.save(cx)).variant("primary").disabled(!text.trim() || stale || redacted(text)))
                .child(press("note-cancel", "Cancel", (cx) => ((this.edited = null), cx.notify())))
            : Row.new()
                .spacing("sm")
                .flex_wrap()
                .child(press("note-edit", "Edit", (cx) => this.edit(cx, one)).icon("pencil").disabled(fixed || secret))
                .child(act("move", one.tier === "loaded" ? "Move to Recall" : "Move to USER.md", "move", one.tier === "loaded" ? "recall" : "user").disabled(fixed))
                .child(act("archive", "Archive", "archive").disabled(fixed))
                .child(act("forget", "Forget", "forget").variant("ghost").disabled(fixed)),
        )
        .child(Card.new().children(facts([["Project", one.project || "Every project"], ["Date", one.date], ["Source", one.source], ["File", one.file], ["Version", String(one.version ?? "")]]))),
    );
  }

  hit(hit) {
    const around = this.around?.id === hit.id ? this.around : null;
    return ScrollArea.new(`memory-hit-${hit.id}`).child(
      Stack.new()
        .inset("lg")
        .spacing("lg")
        .child(Text.new(hit.title || sentence(hit.kind)).size("lg").weight("semibold").wrap())
        .child(Text.new(around ? around.content : hit.excerpt).wrap())
        .when(!around, (el) => el.child(Row.new().child(press("hit-open", "Read around it", (cx) => ask(cx, { type: "memory_open", id: hit.id }, (said) => void (this.chosen === hit.id && (this.around = said)))))))
        .child(Card.new().children(facts([["Kind", sentence(hit.kind)], ["Harness", hit.harness], ["Said by", hit.role], ["Project", hit.project], ["Account", hit.account], ["Date", hit.date]]))),
    );
  }

  about(state) {
    const caps = state.capacities ?? {};
    const days = state.fts_retention_days;
    const words = this.remember.value().trim();
    return ScrollArea.new("memory-about").child(
      Stack.new()
        .inset("lg")
        .spacing("lg")
        .when(state.error, (el) => el.child(line(state.error, "danger")))
        .child(
          Card.new()
            .child(Switch.new("memory-learns").label("Agent memory").checked(!!state.atlas_learns).on_change((on, cx) => ask(cx, { type: "set_atlas_learns", on })))
            .child(Switch.new("memory-recall").label("Prompt recall").checked(!!state.prompt_recall).disabled(!state.atlas_learns).on_change((on, cx) => ask(cx, { type: "set_prompt_recall", on })))
            .child(note(state.atlas_learns ? "Projects share memory once they are linked in Project Settings." : "Prompt recall needs Agent memory.")),
        )
        .child(
          Section.new("New note").child(
            Row.new()
              .spacing("sm")
              .child(Stack.new().flex_1().min_w_0().child(Input.new(this.remember).label("New note")))
              .child(
                press("memory-remember", "Remember", (cx) =>
                  ask(cx, { type: "remember", text: words }, () => {
                    if (this.remember.value().trim() === words) this.remember.set_value("");
                    this.fresh();
                  }),
                )
                  .variant("primary")
                  .disabled(!words),
              ),
          ),
        )
        .child(
          Section.new("Index")
            .children(
              facts([
                ["Notes", String(state.total ?? "Not known")],
                ["USER.md", caps.user_cap ? `${caps.user_used} of ${caps.user_cap} characters` : ""],
                ["Conversations kept", days === undefined ? "" : days === 0 ? "Forever" : plural(days, "day")],
              ]),
            )
            .child(
              Row.new()
                .spacing("sm")
                .child(this.indexing.value ? StatusPill.new("accent", "Indexing") : StatusPill.new("success", "Up to date"))
                .child(press("memory-rebuild", "Rebuild index", (cx) => ask(cx, { type: "memory_rebuild", async: true })).size("sm").disabled(this.indexing.value)),
            ),
        )
        .child(Divider.new())
        .child(this.timelines()),
    );
  }

  /** The timelines of Atlas and of each project, a line for each stretch of entries. */
  timelines() {
    const said = this.timeline;
    const again = (cx) => this.look(cx, this.view);
    const section = Section.new("Timelines").action(press("timelines-list", said ? "All timelines" : "Browse timelines", (cx) => this.look(cx, { pending_only: true })).size("sm"));
    if (!said) return section.child(note("What happened, kept in summaries of summaries."));
    if (said.scopes) {
      const waits = (one) => (one ? ` · ${one.pending_count} to summarize` : "");
      const projects = (store.getState().workspaces.items ?? []).filter((one) => !one.machine && one.group !== "chats");
      const known = new Set(projects.map((one) => one.id));
      const closed = said.scopes.filter((one) => one.scope !== "atlas" && !known.has(one.project_id));
      const row = (id, label, view) => Row.new().child(press(id, label, (cx) => this.look(cx, view)).variant("ghost"));
      return section
        .child(row("timeline-atlas", `Atlas${waits(said.scopes.find((one) => one.scope === "atlas"))}`, { scope: "atlas" }))
        .children(projects.map(({ id, label }) => row(`timeline-${id}`, `${label}${waits(said.scopes.find((one) => one.project_id === id))}`, { project_id: id })))
        .children(closed.map((one, i) => row(`timeline-closed-${i}`, `${one.label}${waits(one)}`, { scope: one.scope })));
    }
    const { scope, lines = [] } = said;
    return section
      .child(Text.new(scope).size("sm").mono().wrap())
      .when(said.omitted_entries, (el) => el.child(note(`${said.omitted_entries} older ${said.omitted_entries === 1 ? "entry" : "entries"} not shown`)))
      .when(lines.length === 0, (el) => el.child(note("No entries yet")))
      .children(
        lines.map(({ lo, hi, width, kind, text }) =>
          Row.new()
            .align("start")
            .spacing("sm")
            .child(Text.new(text).wrap().flex_1().min_w_0())
            .when(width > 1, (el) => el.child(press(`timeline-zoom-${lo}`, "Zoom in", (cx) => this.look(cx, { scope, block: `${lo}-${hi}` })).size("sm").variant("ghost")))
            .when(kind === "summary", (el) => el.child(press(`timeline-forget-${lo}`, "Forget summary", (cx) => ask(cx, { type: "memory_forget_block", scope, lo, width }, (_, cx) => again(cx))).size("sm").variant("ghost"))),
        ),
      );
  }
}
