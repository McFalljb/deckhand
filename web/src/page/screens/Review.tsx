// Per-checkout commit drafts, line-comment drafts bound to a shown diff, and the Review Queue.

import { useEffect, useState } from "preact/hooks";
import { createStore, type StoreApi } from "zustand/vanilla";
import type { Core } from "../../net/core.ts";
import type { CommentRow, FileArg, SessionId, TabId } from "../../net/protocol.ts";
import { Badge, Button, Card, Empty, FIELD, Section } from "../../ui/kit.tsx";
import type { DiffSide, LinePick } from "../../views/Diff.tsx";
import { usePage, useShown } from "../app/context.ts";
import { keyOf } from "../store/page.ts";
import { useCan, useMayEver, useStore } from "../use.ts";
import { words } from "../words.ts";
import { May, Press } from "./look.tsx";

export interface CommitDraft {
  readonly root: FileArg;
  readonly text: string;
  readonly isSending: boolean;
  readonly error: string | null;
}

export interface LineTarget {
  readonly session: SessionId;
  readonly root: FileArg;
  readonly tab: TabId;
  readonly path: string;
  readonly side: DiffSide;
  readonly line: number;
  readonly hunk?: string;
  readonly diffText: string;
}

export interface CommentDraft {
  readonly session: SessionId;
  readonly tab: TabId;
  readonly root: FileArg;
  readonly path: string;
  readonly text: string;
  readonly target: LineTarget | null;
  readonly waitingForLine: boolean;
  readonly sendingToken: number | null;
}

export interface ReviewWorkState {
  readonly gen: number;
  readonly reviewedRoot: FileArg | null;
  readonly commits: ReadonlyMap<FileArg, CommitDraft>;
  readonly comments: ReadonlyMap<string, CommentDraft>;
}

const emptyReview = (gen: number): ReviewWorkState => ({ gen, reviewedRoot: null, commits: new Map(), comments: new Map() });
const reviewStores = new WeakMap<Core, StoreApi<ReviewWorkState>>();
let nextCommentToken = 1;

export const commentDraftKey = (session: SessionId, tab: TabId, root: FileArg, path: string): string =>
  `${session}\0${tab}\0${root}\0${path}`;

const hasChangesTabFor = (tabs: Readonly<Record<string, { readonly shows: { readonly kind: string; readonly root?: FileArg } } | undefined>> | undefined, root: FileArg): boolean =>
  Object.values(tabs ?? {}).some((t) => t?.shows.kind === "changes" && t.shows.root === root);

/** Per-core store for commit drafts (keyed by checkout root), reviewed Changes root, and session-scoped line-comment drafts. */
export function reviewWorkOf(core: Core): StoreApi<ReviewWorkState> {
  let store = reviewStores.get(core);
  if (store) return store;
  store = createStore<ReviewWorkState>(() => emptyReview(0));
  core.holdsUnsent(() => {
    const { commits, comments } = store!.getState();
    return [...commits.values()].some((d) => d.isSending || d.text.trim().length > 0) ||
      [...comments.values()].some((d) => d.sendingToken !== null || d.text.trim().length > 0);
  });
  core.shown.subscribe(({ welcome, link, views }, before) => {
    const pairingEnded = (!welcome && before.welcome) || (link.is === "unpaired" && before.link.is !== "unpaired");
    if (pairingEnded) return store!.setState((s) => emptyReview(s.gen + 1), true);
    const storeChanged = welcome && before.welcome && welcome.store_epoch !== before.welcome.store_epoch;
    if (storeChanged) {
      const { gen, commits, comments } = store!.getState();
      const nextCommits = new Map([...commits].map(([k, v]) => [k, { ...v, isSending: false }]));
      const nextComments = new Map([...comments].map(([k, v]) => [k, { ...v, sendingToken: null }]));
      return store!.setState({ gen: gen + 1, reviewedRoot: null, commits: nextCommits, comments: nextComments }, true);
    }
    const { reviewedRoot } = store!.getState();
    if (link.no !== before.link.no && reviewedRoot !== null) {
      store!.setState({ reviewedRoot: null });
      return;
    }
    if (reviewedRoot !== null && hasChangesTabFor(before.views.tabs, reviewedRoot) && !hasChangesTabFor(views.tabs, reviewedRoot)) {
      store!.setState({ reviewedRoot: null });
    }
  });
  reviewStores.set(core, store);
  return store;
}

/** Records which checkout root core's `file_tree` changes/selected/diff is currently supplying on this link. */
export function setReviewedRoot(core: Core, root: FileArg | null, reqGen?: number, reqLink?: number): void {
  const store = reviewWorkOf(core);
  const shown = core.shown.getState();
  if (reqGen !== undefined && store.getState().gen !== reqGen) return;
  if (reqLink !== undefined && shown.link.no !== reqLink) return;
  if (root !== null && (shown.welcome === null || shown.link.is === "unpaired")) return;
  if (store.getState().reviewedRoot !== root) store.setState({ reviewedRoot: root });
}

export function setCommitDraft(core: Core, root: FileArg, draft: CommitDraft | null): void {
  const store = reviewWorkOf(core);
  const next = new Map(store.getState().commits);
  if (draft && (draft.isSending || draft.text.length > 0 || draft.error)) next.set(root, draft);
  else next.delete(root);
  store.setState({ commits: next });
}

export function setCommentDraft(core: Core, key: string, draft: CommentDraft | null): void {
  const store = reviewWorkOf(core);
  const next = new Map(store.getState().comments);
  if (draft && (draft.sendingToken !== null || draft.target !== null || draft.text.length > 0)) next.set(key, draft);
  else next.delete(key);
  store.setState({ comments: next });
}

/** Attaches a tapped diff line to the comment draft for `(session, tab, root, path)`. Ignored while a comment is being sent. */
export function pickDiffLine(core: Core, session: SessionId, root: FileArg, tab: TabId, path: string, diffText: string, pick: LinePick): void {
  const key = commentDraftKey(session, tab, root, path);
  const prev = reviewWorkOf(core).getState().comments.get(key);
  if (prev?.sendingToken != null) return;
  const target: LineTarget = { session, root, tab, path, side: pick.side, line: pick.line, hunk: pick.hunk, diffText };
  setCommentDraft(core, key, {
    session,
    tab,
    root,
    path,
    text: prev?.text ?? "",
    target,
    waitingForLine: false,
    sendingToken: null,
  });
}

/** Line comment composer bound to `(session, tab, root, path, side, line, diffText)`. If the diff reloads, the draft waits until the user taps a line again. */
export function LineCommentBox(props: {
  readonly root: FileArg;
  readonly tab: TabId;
  readonly session: SessionId;
  readonly path: string;
  readonly diffText: string;
  readonly onAdded: () => void;
}) {
  const page = usePage(), { core } = page;
  const mayAdd = useMayEver(core, "comment.add");
  const key = commentDraftKey(props.session, props.tab, props.root, props.path);
  const draft = useStore(reviewWorkOf(core), (s) => s.comments.get(key));

  // If the diff reloaded under an active line selection, preserve typed text (and any in-flight send token) and wait for a fresh line tap.
  useEffect(() => {
    if (!draft?.target || draft.target.diffText === props.diffText) return;
    if (draft.text.trim() || draft.sendingToken !== null) {
      setCommentDraft(core, key, { ...draft, target: null, waitingForLine: true });
    } else {
      setCommentDraft(core, key, null);
    }
  }, [core, key, draft, props.diffText]);

  if (!mayAdd || !draft) return null;

  const isSending = draft.sendingToken !== null;
  const target = draft.target &&
      draft.target.session === props.session &&
      draft.target.tab === props.tab &&
      draft.target.root === props.root &&
      draft.target.path === props.path &&
      draft.target.diffText === props.diffText
    ? draft.target
    : null;
  const waiting = draft.waitingForLine || (draft.target !== null && target === null);
  const trimmed = draft.text.trim();

  const submit = async () => {
    if (!target || !trimmed || isSending) return;
    const token = nextCommentToken++;
    const reqGen = reviewWorkOf(core).getState().gen;
    setCommentDraft(core, key, { ...draft, target, sendingToken: token });
    const on = { kind: "code" as const, tab: target.tab, path: target.path, line: target.line, ...(target.hunk ? { hunk: target.hunk } : {}) };
    const ended = await page.run("comment.add", { on, text: trimmed, session: target.session });
    const state = reviewWorkOf(core).getState();
    if (state.gen !== reqGen) return;
    const current = state.comments.get(key);
    if (ended.end === "ok") {
      if (current?.sendingToken === token) setCommentDraft(core, key, null);
      props.onAdded();
    } else if (current?.sendingToken === token) {
      setCommentDraft(core, key, { ...current, sendingToken: null });
    }
  };

  const addAct = target
    ? keyOf(["run", "comment.add", { on: { kind: "code", tab: target.tab, path: target.path, line: target.line, ...(target.hunk ? { hunk: target.hunk } : {}) }, text: trimmed, session: target.session }])
    : "waiting";

  return (
    <Card class="mx-1">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <span class="text-sm font-semibold text-primary">
          {target ? `Comment on ${target.path}:${target.line} (${target.side})` : `Comment draft for ${props.path}`}
        </span>
        {waiting ? <Badge tone="warning">Diff reloaded — tap a line</Badge> : null}
      </div>
      {waiting ? <p class="text-sm text-secondary">The diff changed while you were writing. Tap a line on the updated diff to place your comment there.</p> : null}
      <form class="flex flex-wrap items-center gap-2" onSubmit={(e) => (e.preventDefault(), void submit())}>
        <input
          class={FIELD}
          aria-label="Line comment"
          placeholder={waiting ? "Tap a line to re-attach this comment…" : "Write a comment on this line…"}
          value={draft.text}
          readOnly={isSending}
          onInput={(e) => { if (!isSending) setCommentDraft(core, key, { ...draft, text: e.currentTarget.value }); }}
        />
        <Press
          key={addAct}
          command="comment.add"
          intent="primary"
          disabled={!target || !trimmed || isSending}
          does={submit}
        >
          Add comment
        </Press>
        <Button onClick={() => setCommentDraft(core, key, null)}>Cancel</Button>
      </form>
    </Card>
  );
}

/** Review Queue: lists unsent comments for a session and lets the user edit, resolve, delete, clear, or send them. */
export function ReviewQueue(props: { readonly session: SessionId; readonly tab: TabId; readonly refreshKey: number }) {
  const page = usePage(), { core } = page;
  const mayList = useCan(core, "comment.list");
  const mayEdit = useMayEver(core, "comment.edit");
  const linkNo = useShown((s) => s.link.no);

  const [state, setState] = useState<{ readonly loading: boolean; readonly rows: readonly CommentRow[]; readonly error: string | null }>({ loading: true, rows: [], error: null });
  const [editing, setEditing] = useState<{ readonly comment: CommentRow["comment"]; readonly text: string } | null>(null);
  const [reloadTick, setReloadTick] = useState(0);

  useEffect(() => {
    if (!mayList) return;
    let dead = false;
    setState((cur) => ({ ...cur, loading: true, error: null }));
    void core.run("comment.list", { session: props.session }).then((ended) => {
      if (dead) return;
      if (ended.end === "ok") setState({ loading: false, rows: ended.reply.comments, error: null });
      else setState({ loading: false, rows: [], error: words(ended) ?? "Couldn't read comments." });
    });
    return () => void (dead = true);
  }, [core, mayList, props.session, props.refreshKey, reloadTick, linkNo]);

  const reload = () => setReloadTick((n) => n + 1);
  const hasTabComments = state.rows.some((r) => r.tab === props.tab);

  const saveEdit = async () => {
    if (!editing || !editing.text.trim()) return;
    const ended = await page.run("comment.edit", { comment: editing.comment, text: editing.text.trim() });
    if (ended.end === "ok") (setEditing(null), reload());
  };

  return (
    <Section
      title="Review Queue"
      count={state.rows.length}
      end={state.rows.length ? (
        <div class="flex flex-wrap gap-1">
          {hasTabComments ? (
            <Press
              key={keyOf(["run", "comment.send", { session: props.session, which: { tab: props.tab } }])}
              command="comment.send"
              intent="primary"
              does={async () => {
                const ended = await page.run("comment.send", { session: props.session, which: { tab: props.tab } });
                if (ended.end === "ok") reload();
              }}
            >
              Send tab comments
            </Press>
          ) : null}
          <Press
            key={keyOf(["run", "comment.send", { session: props.session, which: { all: true } }])}
            command="comment.send"
            intent={hasTabComments ? "plain" : "primary"}
            does={async () => {
              const ended = await page.run("comment.send", { session: props.session, which: { all: true } });
              if (ended.end === "ok") reload();
            }}
          >
            Send all
          </Press>
          <Press
            key={keyOf(["run", "comment.clear", { session: props.session }])}
            command="comment.clear"
            intent="danger"
            does={async () => {
              const ended = await page.run("comment.clear", { session: props.session });
              if (ended.end === "ok") reload();
            }}
          >
            Clear all
          </Press>
        </div>
      ) : null}
    >
      <May command="comment.list">
        {state.loading && !state.rows.length ? <Empty>Reading comments…</Empty> : null}
        {state.error ? <Empty>{state.error}</Empty> : null}
        {!state.loading && !state.error && !state.rows.length ? <Empty>No unsent comments.</Empty> : null}
        <div class="flex flex-col gap-2 px-1">
          {state.rows.map((row) => {
            const isEditing = !row.shortened && editing?.comment === row.comment;
            const where = [row.path && (row.line ? `${row.path}:${row.line}` : row.path), row.what].filter(Boolean).join(" · ");
            return (
              <Card key={`${row.comment} ${row.resolved} ${row.text}`}>
                <div class="flex flex-wrap items-center gap-2">
                  <span class="min-w-0 flex-1 truncate text-sm font-semibold text-secondary">#{row.number} · {where}</span>
                  {row.resolved ? <Badge tone="success">Resolved</Badge> : null}
                </div>
                {isEditing ? (
                  <form class="flex flex-wrap items-center gap-2" onSubmit={(e) => (e.preventDefault(), void saveEdit())}>
                    <input
                      class={FIELD}
                      aria-label={`Edit comment #${row.number}`}
                      value={editing.text}
                      onInput={(e) => setEditing({ comment: row.comment, text: e.currentTarget.value })}
                    />
                    <Press
                      key={keyOf(["run", "comment.edit", { comment: row.comment, text: editing.text.trim() }])}
                      command="comment.edit"
                      intent="primary"
                      disabled={!editing.text.trim()}
                      does={saveEdit}
                    >
                      Save comment
                    </Press>
                    <Button onClick={() => setEditing(null)}>Cancel</Button>
                  </form>
                ) : (
                  <p class="whitespace-pre-wrap break-words text-md text-primary">{row.text}</p>
                )}
                <div class="flex flex-wrap gap-1">
                  {mayEdit && !row.shortened && !isEditing ? <Button key={`edit:${row.comment}:${row.text}`} onClick={() => setEditing({ comment: row.comment, text: row.text })}>Edit</Button> : null}
                  <Press
                    key={keyOf(["run", "comment.resolve", { comment: row.comment, resolved: !row.resolved }])}
                    command="comment.resolve"
                    does={async () => {
                      const ended = await page.run("comment.resolve", { comment: row.comment, resolved: !row.resolved });
                      if (ended.end === "ok") reload();
                    }}
                  >
                    {row.resolved ? "Reopen" : "Resolve"}
                  </Press>
                  <Press
                    key={keyOf(["run", "comment.delete", { comment: row.comment }])}
                    command="comment.delete"
                    intent="danger"
                    does={async () => {
                      const ended = await page.run("comment.delete", { comment: row.comment });
                      if (ended.end === "ok") reload();
                    }}
                  >
                    Delete
                  </Press>
                </div>
              </Card>
            );
          })}
        </div>
      </May>
    </Section>
  );
}
