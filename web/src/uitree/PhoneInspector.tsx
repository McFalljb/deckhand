// The phone's persistent pull-up Inspector (Phone Study 03): the session's side panels above the
// composer, in three states the user alone moves between.
// - collapsed: a dot for an unread update, todo progress, Crew and open question counts;
// - peek: the latest update, progress and section jumps while the terminal and composer stay usable;
// - expanded: tasks, the Crew (each worker its own reply box, optional pause/resume, confirmed tab close),
//   background shells, mod panels and usage.
// An incoming update changes what is drawn (the dot, a count) and nothing else: no focus moves, no
// state opens, nothing reaches the terminal. Replies, answers and pauses go through their own
// callbacks (each a worker's or a question's own action); their drafts are inspector.ts's.
// The Questions list is non-blocking: grouped Waiting for you / Work continues / Answered, a draft
// per question, and closing it puts focus and the caret back where they were.

import { useEffect, useLayoutEffect, useReducer, useRef, useState } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { UiIcon } from "./Renderer.tsx";
import { groupQuestions, LEVELS, sideDrafts, SideDrafts, summary, type InspectorLevel, type InspectorModel, type InspectorWorker, type Question } from "./inspector.ts";

export interface InspectorActions {
  // a reply's outcome, as an answer's: false, {ok: false} or a rejection keeps the draft
  reply(workerId: string, text: string): void | boolean | Promise<boolean | { ok: boolean } | void>;
  pause?(workerId: string, paused: boolean): void;
  closeTab(workerId: string): void;
  openShell?(shellId: string): Promise<boolean>;
  // an answer's outcome: false (or {ok: false}, or a rejection) keeps the reply as a draft to send again
  answer(questionId: string, text: string): void | boolean | Promise<boolean | { ok: boolean } | void>;
  readNotes?(): void; // the user opened the updates
  pin?(noteId: string): void;
}

// Where focus and the caret were before the Questions list opened.
export interface ReturnPoint {
  el: HTMLElement | null;
  start: number | null;
  end: number | null;
}
export function returnPoint(doc: Document | undefined = globalThis.document): ReturnPoint {
  const el = (doc?.activeElement as HTMLElement | null) ?? null;
  const f = el as HTMLInputElement | null;
  return { el, start: typeof f?.selectionStart === "number" ? f.selectionStart : null, end: typeof f?.selectionEnd === "number" ? f.selectionEnd : null };
}
function restore(p: ReturnPoint | null) {
  if (!p?.el?.focus) return;
  p.el.focus({ preventScroll: true });
  if (p.start !== null && p.end !== null) (p.el as HTMLInputElement).setSelectionRange?.(p.start, p.end);
}

const TITLES: Record<string, string> = { overview: "Inspector", details: "Session details", questions: "Questions", notes: "Agent updates", todo: "Todos", crew: "Crew", shells: "Background shells", usage: "Usage" };

// An action's outcome: taken unless false, {ok: false}, a throw or a rejection.
async function taken(send: () => unknown): Promise<boolean> {
  try {
    const v = await send();
    return v !== false && !(v && typeof v === "object" && (v as { ok?: unknown }).ok === false);
  } catch {
    return false;
  }
}

// onSend returning a promise owns the draft (it clears it once the send is confirmed); else the
// draft goes as it is sent.
function Draft(props: { k: string; label: string; placeholder: string; disabled?: boolean; onSend: (text: string) => void | Promise<unknown>; send: string }) {
  const [, tick] = useReducer((x: number) => x + 1, 0);
  const text = sideDrafts.get(props.k);
  const go = () => {
    const t = sideDrafts.get(props.k).trim();
    if (!t || props.disabled) return;
    const r = props.onSend(t);
    if (r instanceof Promise) void r.then(() => tick(0), () => tick(0));
    else sideDrafts.clear(props.k);
    tick(0);
  };
  return (
    <div class="uit-reply">
      <textarea
        class="uit-reply-box"
        rows={2}
        aria-label={props.label}
        placeholder={props.placeholder}
        value={text}
        onInput={(e) => {
          sideDrafts.set(props.k, (e.currentTarget as HTMLTextAreaElement).value);
          tick(0);
        }}
        onKeyDown={(e: KeyboardEvent) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !(e as any).isComposing) (e.preventDefault(), go());
        }}
      />
      <button type="button" class={"uit-btn uit-tap" + (text.trim() && !props.disabled ? " primary" : "")} aria-label={props.send} disabled={!text.trim() || props.disabled} onClick={go}>
        Send
      </button>
    </div>
  );
}

export interface CoreInspector {
  questions: number;
  done: number;
  total: number;
  content: ComponentChildren;
  notices: ComponentChildren;
  expand?: { step: string; send(): boolean };
  unfoldQuestions?(): void;
  jumpRef?: { current?: (target: "questions" | "crew" | "details") => void };
}

export function PhoneInspector(props: {
  core?: CoreInspector;
  offline?: string;
  model: InspectorModel;
  actions: InspectorActions;
  canSend?: boolean; // this page has the view (handoff): else replies wait as drafts
  epoch?: number; // the handoff epoch: a change drops open decisions (a close confirm, an open question)
  panel?: (id: string) => ComponentChildren; // a mod panel's own content
}) {
  const m = props.model;
  const s = summary(m);
  const core = props.core;
  if (core && !m.questions.length) s.open = core.questions;
  if (core && !m.todos.length) {
    s.done = core.done;
    s.total = core.total;
  }
  const [level, setLevel] = useState<InspectorLevel>("collapsed");
  const [view, setView] = useState("overview");
  const [confirmClose, setConfirmClose] = useState("");
  const [questions, setQuestions] = useState<ReturnPoint | null>(null);
  const drag = useRef<{ y: number; id: number } | null>(null);
  const canSend = props.canSend !== false;
  // a new session: its own view (drafts are kept by session anyway)
  useEffect(() => {
    setView("overview");
    setConfirmClose("");
  }, [m.sessionId]);
  useLayoutEffect(() => setConfirmClose(""), [props.epoch, view, canSend]);

  const step = (d: number) => {
    const i = Math.max(0, Math.min(2, LEVELS.indexOf(level) + d));
    setLevel(LEVELS[i]);
    if (i === 0) setView("overview");
  };
  const open = (v: string) => {
    setView(v);
    if (v === "questions" || v === "details") setLevel("expanded");
    else if (level === "collapsed") setLevel("peek");
    if (v === "notes") props.actions.readNotes?.();
  };
  // The header and tab strip open this same tray, never a second Inspector.
  useLayoutEffect(() => {
    const ref = core?.jumpRef;
    if (!ref) return;
    ref.current = (target) => {
      if (target === "questions" && m.questions.length) setQuestions(returnPoint());
      else open(target === "crew" && !m.crew.length ? "details" : target);
    };
    return () => { ref.current = undefined; };
  });
  const back = () => setView(view.startsWith("worker:") ? "crew" : view.startsWith("shell:") ? "shells" : "overview");
  const worker = view.startsWith("worker:") ? m.crew.find((w) => w.id === view.slice(7)) : undefined;
  const shell = view.startsWith("shell:") ? m.shells.find((x) => x.id === view.slice(6)) : undefined;
  const panel = view.startsWith("panel:") ? m.panels.find((x) => x.id === view.slice(6)) : undefined;
  const title = worker?.name ?? shell?.title ?? panel?.title ?? TITLES[view] ?? "Inspector";
  const isOpen = level !== "collapsed";
  const full = level === "expanded";
  const details = isOpen && (view === "details" || view === "questions");
  // The stock compact tree sends only the bar, then a summary, then the actual rows. Follow
  // its two size intents only after a user asks, once per step (the node id stays the same).
  const sentStep = useRef<string>();
  useLayoutEffect(() => {
    if (!details || !canSend || !core?.expand) {
      sentStep.current = undefined;
      if (details && canSend && view === "questions") core?.unfoldQuestions?.();
      return;
    }
    // A newer tree can refuse a stale press. Retry with its fresh intent, not after success.
    const { step, send } = core.expand;
    if (sentStep.current !== step) sentStep.current = send() ? step : undefined;
  }, [details, canSend, view, core?.expand]);
  const latest = m.notes[0];
  const unread = m.notes.filter((n) => n.fresh).length;
  const pct = s.total ? Math.round((100 * s.done) / s.total) : 0;
  const active = m.todos.find((t) => !t.done);

  const row = (onClick: () => void, title: string, meta: ComponentChildren, icon?: string, task?: string) => (
    <button type="button" class="uit-insp-row uit-tap" onClick={onClick}>
      {icon ? <UiIcon name={icon} /> : null}
      <span class="uit-grow"><strong class="uit-cut">{title}</strong>{task ? <small class="uit-cut">{task}</small> : null}</span>
      <small>{meta}</small>
      <UiIcon name="chevron_right" />
    </button>
  );

  const crewCount = [s.working && `${s.working} working`, s.waiting && `${s.waiting} waiting`].filter(Boolean).join(" · ") || String(m.crew.length);
  const crewRows = () => m.crew.map((w) => {
    const draft = sideDrafts.get(SideDrafts.worker(m.sessionId, w.id)).trim();
    return <div key={w.id}>{row(() => open("worker:" + w.id), w.name, <WorkerStatus state={w.state} />, "crew", [draft && "Draft", w.task].filter(Boolean).join(" · "))}</div>;
  });
  let body: ComponentChildren = null;
  if (props.offline) {
    body = <div role="status" class="uit-insp-worker"><b>Offline · {props.offline}</b><small>Reconnect to see current activity and use session controls.</small></div>;
  } else if (worker) {
    const k = SideDrafts.worker(m.sessionId, worker.id);
    const paused = worker.state === "paused";
    const waits = worker.model === "pi" && worker.state === "waiting";
    body = (
      <>
        <div class="uit-insp-worker">
          <b>{worker.task}</b>
          <small>{worker.model} · <WorkerStatus state={worker.state} /></small>
        </div>
        {(worker.sent ?? []).map((t, i) => <div key={i} class="uit-insp-sent"><small>To {worker.name}</small>{t}</div>)}
        <Draft k={k} label={`Reply to ${worker.name}`} placeholder={`Message ${worker.name}…`} send={`Send to ${worker.name}`} disabled={!canSend || worker.state === "stopped" || waits} onSend={async (t) => {
            if ((await taken(() => props.actions.reply(worker.id, t))) && sideDrafts.get(k).trim() === t) sideDrafts.clear(k);
          }} />
        <small class="uit-insp-private">{waits ? "Reply in the tab before sending another prompt." : worker.state === "stopped" ? "Restart the tab to send a message." : `Only to ${worker.name}. Your main prompt won’t change.`}</small>
        <div class="uit-row-end">
          {props.actions.pause && worker.state !== "stopped" ? (
            <button type="button" class="uit-btn uit-tap" disabled={!canSend} onClick={() => props.actions.pause?.(worker.id, !paused)}>
              {paused ? `Resume ${worker.name}` : `Pause ${worker.name}`}
            </button>
          ) : null}
          {worker.pinned ? null : confirmClose === worker.id ? (
            <span class="uit-confirm" role="group" aria-label={`Close tab… ${worker.name}`}>
              <span>Close “{worker.name}”? This removes the tab and ends any process running in it.</span>
              <button type="button" class="uit-btn uit-tap" onClick={() => setConfirmClose("")}>Cancel</button>
              <button type="button" class="uit-btn danger uit-tap" disabled={!canSend} onClick={() => (setConfirmClose(""), props.actions.closeTab(worker.id))}>Close tab…</button>
            </span>
          ) : (
            <button type="button" class="uit-btn danger uit-tap" disabled={!canSend} onClick={() => setConfirmClose(worker.id)}>Close tab…</button>
          )}
        </div>
      </>
    );
  } else if (shell) {
    body = (
      <>
        <div class="uit-insp-worker"><b>Process: {shell.status}</b></div>
        {shell.output?.trim() ? <pre class="uit-insp-log">{shell.output}</pre> : (
          <p class="uit-muted" role="status">{shell.output === undefined ? "Output unavailable here. View it in the shell tab." : shell.output === null ? "Loading output…" : "No output yet"}</p>
        )}
        {props.actions.openShell ? <button type="button" class="uit-btn uit-tap" disabled={!canSend} onClick={async () => {
          if (await props.actions.openShell?.(shell.id)) step(-2);
        }}>Open shell</button> : null}
      </>
    );
  } else if (panel) {
    body = (
      <>
        <small class="uit-insp-origin">From {panel.provider}</small>
        {props.panel?.(panel.id) ?? <p>{panel.meta}</p>}
      </>
    );
  } else if (details && core) {
    body = core.expand ? <p class="uit-muted" role="status">Loading session details…</p> : <div class="uit-insp-core" data-view={view}>{core.content}</div>;
  } else if (view === "notes") {
    body = m.notes.map((n) => (
      <article key={n.id} class="uit-insp-note">
        <div class="uit-row">
          <b>{n.author}</b>
          <small>{n.pinned ? "Pinned" : "Update"}</small>
          {props.actions.pin ? <button type="button" class="uit-btn uit-tap" onClick={() => props.actions.pin!(n.id)}>{n.pinned ? "Unpin" : "Pin"}</button> : null}
        </div>
        <p>{n.text}</p>
      </article>
    ));
  } else if (view === "todo") {
    body = (
      <>
        <div class="uit-progress" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100} aria-label="Todo progress"><i style={{ width: `${pct}%` }} /></div>
        {m.todos.map((t, i) => <div key={i} class={"uit-insp-task" + (t.done ? " done" : "")}>{t.done ? "✓ " : t === active ? "● " : "○ "}{t.text}</div>)}
      </>
    );
  } else if (view.startsWith("worker:") || view.startsWith("panel:") || view.startsWith("shell:")) {
    body = <p role="status" class="uit-muted">This item is no longer in the session.</p>;
  } else if (view === "crew") {
    body = crewRows();
  } else if (view === "shells") {
    body = m.shells.map((x) => <div key={x.id}>{row(() => open("shell:" + x.id), x.title, x.status)}</div>);
  } else if (view === "usage") {
    body = m.usage.map((u) => (
      <div key={u.name} class="uit-insp-task">
        <b>{u.name}</b> <small>{u.pct}% this week</small>
        <div class="uit-progress"><i style={{ width: `${u.pct}%` }} /></div>
      </div>
    ));
  } else {
    body = (
      <>
        {latest ? (
          <button type="button" class="uit-insp-latest" onClick={() => open("notes")}>
            <span class="uit-row"><strong>{latest.author}</strong><small>{unread ? `${unread} new` : "Latest update"}</small></span>
            <span class="uit-insp-note-text">{latest.text}</span>
          </button>
        ) : null}
        {row(() => s.open && !m.questions.length ? open("questions") : setQuestions(returnPoint()), "Questions", s.open ? `${s.open} open` : "None open", "question")}
        {s.total ? (
          <div class="uit-insp-progress">
            {row(() => open(m.todos.length ? "todo" : "details"), "Todos", `${s.done} / ${s.total}`, "todo")}
            <div class="uit-progress" role="progressbar" aria-label="Todo progress" aria-valuenow={pct}><i style={{ width: `${pct}%` }} /></div>
            {full && active ? <div class="uit-insp-task">● {active.text}</div> : null}
          </div>
        ) : null}
        {m.crew.length ? row(() => open("crew"), "Crew", crewCount, "crew") : null}
        {full && m.crew.length ? <div class="uit-insp-inline">{crewRows()}</div> : null}
        {m.shells.length ? row(() => open("shells"), "Background shells", String(m.shells.length), "terminal") : null}
        {full && m.shells.length ? <div class="uit-insp-inline">{m.shells.map((x) => <div key={x.id}>{row(() => open("shell:" + x.id), x.title, x.status)}</div>)}</div> : null}
        {m.panels.map((p) => <div key={p.id}>{row(() => open("panel:" + p.id), p.title, p.meta)}</div>)}
        {m.usage.length ? row(() => open("usage"), "Usage", `${m.usage[0].pct}% · week`, "usage") : null}
        {core ? row(() => open("details"), "Session details", "", "layers") : null}
        {!s.total && !m.crew.length && !m.shells.length && !core ? <p class="uit-muted">Agent updates and tasks appear here as work starts.</p> : null}
      </>
    );
  }

  return (
    <>
      <section class={"uit-insp uit-insp-" + level} aria-label="Session inspector" data-session={m.sessionId}>
        <div
          class="uit-insp-handle"
          onPointerDown={(e: PointerEvent) => {
            if (e.button !== 0 || (e.target as Element).closest?.("[data-size]")) return;
            drag.current = { y: e.clientY ?? 0, id: e.pointerId };
          }}
          onPointerCancel={() => (drag.current = null)}
          onPointerUp={(e: PointerEvent) => {
            const d = drag.current;
            drag.current = null;
            if (!d || d.id !== e.pointerId) return;
            const dy = d.y - (e.clientY ?? 0);
            if (Math.abs(dy) >= 30) step(dy > 0 ? 1 : -1);
          }}
        >
          {isOpen && view !== "overview" ? <button type="button" class="uit-btn uit-tap" aria-label="Previous inspector view" onClick={back}>‹</button> : null}
          <button
            type="button"
            class="uit-insp-title uit-tap"
            aria-expanded={isOpen ? "true" : "false"}
            aria-label={`${isOpen ? "Collapse" : "Open"} inspector`}
            onClick={() => (isOpen ? step(-2) : setLevel("peek"))}
            onKeyDown={(e: KeyboardEvent) => {
              if (e.key === "ArrowUp") (e.preventDefault(), step(1));
              else if (e.key === "ArrowDown") (e.preventDefault(), step(-1));
            }}
          >
            <UiIcon name="sidebar_right" />
            <b class="uit-cut">{isOpen ? title : "Inspector"}</b>
            {s.fresh && view === "overview" ? <i class="uit-insp-dot" aria-label="New update" /> : null}
            <span class="uit-grow" />
            {!isOpen && !props.offline ? (
              <span class="uit-insp-summary">
                {s.total ? <span class="uit-insp-chip" aria-label={`Todos ${s.done} of ${s.total}`}><UiIcon name="todo" />{s.done}/{s.total}</span> : null}
                {m.crew.length ? <span class="uit-insp-chip" aria-label={`Crew ${m.crew.length}, ${crewCount}`}><UiIcon name="crew" />{m.crew.length}</span> : null}
                {s.open ? <span class="uit-insp-chip" aria-label={`${s.open} open questions`}><UiIcon name="question" />{s.open}</span> : null}
                <UiIcon name="chevron_up" />
              </span>
            ) : null}
          </button>
          {isOpen ? (
            <>
              <button type="button" class="uit-btn uit-tap" data-size="" aria-label={full ? "Peek at inspector" : "Expand inspector"} onClick={() => step(full ? -1 : 1)}><UiIcon name={full ? "shrink" : "expand"} /></button>
              <button type="button" class="uit-btn uit-tap" data-size="" aria-label="Close inspector" onClick={() => step(-2)}><UiIcon name="chevron_down" /></button>
            </>
          ) : null}
        </div>
        {isOpen || core?.notices ? (
          <div class="uit-insp-body" key={view}>
            {!details || core?.expand ? core?.notices : null}
            {isOpen ? body : null}
          </div>
        ) : null}
      </section>
      {questions && !props.offline ? (
        <QuestionsSheet
          questions={m.questions}
          sessionId={m.sessionId}
          actions={props.actions}
          canSend={canSend}
          epoch={props.epoch}
          onClose={() => {
            const p = questions;
            setQuestions(null);
            queueMicrotask(() => restore(p));
          }}
        />
      ) : null}
    </>
  );
}

function WorkerStatus({ state }: Pick<InspectorWorker, "state">) {
  const mark = { waiting: "mark_waiting", working: "mark_working", paused: "pause", stopped: "mark_exited", idle: "mark_idle", error: "mark_error", unknown: "info" }[state];
  return <span class="uit-worker-status" data-state={state}><UiIcon name={mark} />{workerLabel[state]}</span>;
}

const workerLabel: Record<InspectorWorker["state"], string> = {
  waiting: "Waiting for you", working: "Working", paused: "Paused", stopped: "Stopped", idle: "Idle", error: "Error", unknown: "Unknown",
};

// The Questions list: from the Bridge (sessionId null: every session) or a session's header or
// Inspector (scoped, widened on request). Answers go through each question's own action; the list
// shows "answered" when the harness says so, never on the tap alone.
export function QuestionsSheet(props: {
  questions: readonly Question[];
  sessionId: number | null;
  actions: Pick<InspectorActions, "answer">;
  canSend?: boolean;
  epoch?: number;
  onClose: () => void;
}) {
  const [scoped, setScoped] = useState(props.sessionId !== null);
  const [answeredTab, setAnsweredTab] = useState(false);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [sending, setSending] = useState<ReadonlySet<string>>(new Set()); // in flight
  const [sent, setSent] = useState<ReadonlySet<string>>(new Set()); // taken; the harness has not said answered yet
  const [failed, setFailed] = useState<ReadonlySet<string>>(new Set());
  useEffect(() => setActiveId(null), [props.epoch]); // the view moved away and back: decide afresh
  const g = groupQuestions(props.questions, scoped ? props.sessionId : null);
  const q = activeId ? props.questions.find((x) => x.id === activeId) : undefined;
  const canSend = props.canSend !== false;
  const edit = (xs: ReadonlySet<string>, id: string, on: boolean) => {
    const out = new Set(xs);
    if (on) out.add(id);
    else out.delete(id);
    return out;
  };
  // The draft stays until the answer is taken (a failure keeps it to send again); a preset choice
  // never clears a reply being written, and typing meanwhile is kept.
  const answer = async (text: string) => {
    if (!q || q.answered || !canSend || !text.trim() || sending.has(q.id)) return;
    const id = q.id, key = SideDrafts.question(id), t = text.trim();
    setSending((xs) => edit(xs, id, true));
    setFailed((xs) => edit(xs, id, false));
    let ok = false;
    try {
      const r = await props.actions.answer(id, t);
      ok = r !== false && !(r && typeof r === "object" && r.ok === false);
    } catch {
      ok = false;
    } finally {
      setSending((xs) => edit(xs, id, false));
    }
    if (ok) {
      if (sideDrafts.get(key).trim() === t) sideDrafts.clear(key);
      setSent((xs) => edit(xs, id, true));
    } else setFailed((xs) => edit(xs, id, true));
  };
  const item = (x: Question) => (
    <button key={x.id} type="button" class="uit-insp-row uit-tap" onClick={() => setActiveId(x.id)}>
      <span class="uit-grow">
        <small>{x.sessionName} · {x.from}{sideDrafts.get(SideDrafts.question(x.id)) && !x.answered ? " · Draft" : ""}</small>
        <b>{x.title}</b>
      </span>
    </button>
  );
  const section = (title: string, xs: Question[]) =>
    xs.length ? (
      <div class="uit-q-group" role="group" aria-label={title}>
        <h4 class="uit-q-cap">{title} · {xs.length}</h4>
        {xs.map(item)}
      </div>
    ) : null;
  return (
    <div class="uit-sheet-layer">
      <section
        class="uit-sheet uit-q-sheet"
        role="dialog"
        aria-label="Questions"
        onKeyDown={(e: KeyboardEvent) => {
          if (e.key === "Escape") (e.preventDefault(), props.onClose());
        }}
      >
        <div class="uit-row">
          {q ? <button type="button" class="uit-btn uit-tap" aria-label="Back to questions" onClick={() => setActiveId(null)}>‹</button> : null}
          <h3 class="uit-grow">{q ? q.sessionName : "Questions"}</h3>
          <button type="button" class="uit-btn uit-tap" aria-label="Close questions" onClick={props.onClose}>×</button>
        </div>
        {q ? (
          <div class="uit-q-detail">
            <small>{q.from} · {q.sessionName}</small>
            <h3 class="uit-q-title">{q.title}</h3>
            <p>{q.body}</p>
            {q.answered ? (
              <div class="uit-q-answer"><small>Answered</small><b>{q.answered}</b></div>
            ) : sent.has(q.id) ? (
              <p class="uit-muted" role="status">Sent. Waiting for the agent to confirm.</p>
            ) : (
              <>
                {sending.has(q.id) ? <p class="uit-muted" role="status">Sending…</p> : null}
                {failed.has(q.id) ? <p class="uit-tone-4" role="alert">Not sent. Your reply is kept: try again.</p> : null}
                <small class={q.blocking === true ? "uit-tone-4" : "uit-muted"}>
                  {q.blocking === true ? "This session is waiting for your answer." : q.blocking === false ? "Work continues without a reply." : "Whether work waits on this is not known."}
                </small>
                <div class="uit-row uit-q-choices">
                  {q.choices.map((c) => <button key={c} type="button" class="uit-btn uit-tap" disabled={!canSend || sending.has(q.id)} onClick={() => void answer(c)}>{c}</button>)}
                </div>
                <Draft k={SideDrafts.question(q.id)} label="Question reply" placeholder="Or write a reply…" send="Send answer" disabled={!canSend || sending.has(q.id)} onSend={answer} />
              </>
            )}
          </div>
        ) : (
          <>
            <div class="uit-row" role="tablist" aria-label="Questions">
              <button type="button" role="tab" class="uit-chip" aria-selected={!answeredTab} onClick={() => setAnsweredTab(false)}>Open · {g.waiting.length + g.continues.length + g.unknown.length}</button>
              <button type="button" role="tab" class="uit-chip" aria-selected={answeredTab} onClick={() => setAnsweredTab(true)}>Answered · {g.answered.length}</button>
            </div>
            {props.sessionId !== null ? (
              <div class="uit-row">
                <small class="uit-grow">{scoped ? "This session" : "All sessions"}</small>
                <button type="button" class="uit-btn" onClick={() => setScoped(!scoped)}>{scoped ? "Show all sessions" : "This session only"}</button>
              </div>
            ) : null}
            {answeredTab
              ? section("Answered", g.answered) ?? <p class="uit-muted">No answers here yet.</p>
              : g.waiting.length + g.continues.length + g.unknown.length
                ? [section("Waiting for you", g.waiting), section("Work continues", g.continues), section("Other questions", g.unknown)]
                : <p class="uit-muted">No open questions.</p>}
          </>
        )}
      </section>
    </div>
  );
}

// Explicit handoff: another device has the view. Nothing goes from here until the user takes it.
export function HandoffBanner(props: { by: string; mac: boolean; onTake: () => void }) {
  return (
    <div class="uit-handoff" role="status">
      <span class="uit-grow">{props.by ? `Viewed in ${props.by}` : "Your Mac is showing these sessions"}. Your drafts stay on this device.</span>
      <button type="button" class="uit-btn primary uit-tap" onClick={props.onTake}>{props.mac ? "View here" : "Take Back"}</button>
    </div>
  );
}
