// Git changes for one checkout: staged/unstaged/committed lists, j/k navigation, partly staged diff switching,
// stage/unstage, per-checkout commit drafts, checkout switching, line comments, and Review Queue.
// `changes.discard` is intentionally not built for browsers.

import { useEffect, useLayoutEffect, useMemo, useState } from "preact/hooks";
import type { Core } from "../../net/core.ts";
import type { ChangeRow, ChangesListReply, FileArg, GitState, SelectedChange, SessionId, TabId } from "../../net/protocol.ts";
import { Badge, Button, Chip, cx, Empty, FIELD, Row, Section, type Tone } from "../../ui/kit.tsx";
import { DiffView, firstHunkLine, type LinePick } from "../../views/Diff.tsx";
import { usePage, useShown, useUi, useViews } from "../app/context.ts";
import { says } from "../doc/document.ts";
import { Documents } from "../doc/documents.ts";
import { shown } from "../doc/text.ts";
import { keyOf } from "../store/page.ts";
import { useCan, useMayEver, useStore } from "../use.ts";
import { named, words } from "../words.ts";
import { joinPath } from "./FileActions.tsx";
import { Press } from "./look.tsx";
import { commentDraftKey, LineCommentBox, pickDiffLine, ReviewQueue, reviewWorkOf, setCommitDraft, setReviewedRoot, type CommitDraft } from "./Review.tsx";

const STATUS: { readonly [G in GitState]: readonly [string, Tone] } = {
  clean: ["Clean", "plain"],
  modified: ["Modified", "info"],
  added: ["Added", "success"],
  deleted: ["Deleted", "danger"],
  renamed: ["Renamed", "info"],
  untracked: ["New", "success"],
  ignored: ["Ignored", "plain"],
  conflicted: ["Conflict", "warning"],
};

interface ChangeEntry {
  readonly row: ChangeRow;
  readonly staged: boolean;
}

const entryKey = ({ row, staged }: ChangeEntry): string =>
  `${row.scope}:${staged ? "staged" : "unstaged"}:${row.file.state}:${row.file.path}`;
const sameSelected = (a: SelectedChange | undefined, entry: ChangeEntry): boolean =>
  a !== undefined && a.scope === entry.row.scope && a.staged === entry.staged && a.file.path === entry.row.file.path && a.file.state === entry.row.file.state;
const countOf = (n: number | undefined, sign: string) => (n && n > 0 ? `${sign}${n}` : "");

const LIST_TRIES = 10;
const LIST_POLL_MS = 400;

export function Changes(props: { readonly tab: TabId; readonly root: FileArg; readonly session: SessionId }) {
  const page = usePage(), { core } = page;
  const isPhone = useUi((s) => s.isPhone);
  const linkNo = useShown((s) => s.link.no);
  const ft = useViews((views) => views.file_tree);
  const unsentComments = useViews((views) => views.sessions?.[props.session]?.unsent_comments ?? 0);

  const maySelect = useMayEver(core, "changes.select");
  const mayStage = useMayEver(core, "changes.stage");
  const mayUnstage = useMayEver(core, "changes.unstage");
  const mayCommit = useMayEver(core, "changes.commit");
  const mayOpenChanges = useMayEver(core, "changes.open");
  const mayOpenFile = useMayEver(core, "file.open");
  const mayComment = useMayEver(core, "comment.add");
  const mayListComments = useMayEver(core, "comment.list");
  const canListChanges = useCan(core, "changes.list");

  const reviewedRoot = useStore(reviewWorkOf(core), (s) => s.reviewedRoot);
  // Core's `file_tree` changes/selected/diff belong to the client's reviewed checkout (`chosen`) when one is set,
  // independent of `file_tree.root`; only before any `changes.open`/`changes.select` does core fall back to `file_tree.root`.
  const useView = ft !== undefined && (reviewedRoot !== null ? reviewedRoot === props.root : ft.root === props.root);
  const [listTick, setListTick] = useState(0);
  const [fetched, setFetched] = useState<{ readonly tab: TabId; readonly root: FileArg; readonly loading: boolean; readonly reply: ChangesListReply | null; readonly error: string | null }>({
    tab: props.tab,
    root: props.root,
    loading: false,
    reply: null,
    error: null,
  });

  // When core's `file_tree` is supplying another checkout's changes, read this tab's own checkout via `changes.list`.
  useEffect(() => {
    if (useView || !canListChanges) return;
    let dead = false;
    let timer: number | undefined;
    const poll = async (tries: number) => {
      setFetched((cur) => (cur.tab === props.tab && cur.root === props.root
        ? { ...cur, loading: true, error: null }
        : { tab: props.tab, root: props.root, loading: true, reply: null, error: null }));
      const ended = await core.run("changes.list", { tab: props.tab });
      if (dead) return;
      if (ended.end !== "ok") return setFetched({ tab: props.tab, root: props.root, loading: false, reply: null, error: words(ended) ?? "Couldn't read changes." });
      setFetched({ tab: props.tab, root: props.root, loading: ended.reply.loading, reply: ended.reply, error: null });
      if (ended.reply.loading && tries > 0) timer = window.setTimeout(() => void poll(tries - 1), LIST_POLL_MS);
    };
    void poll(LIST_TRIES);
    return () => {
      dead = true;
      window.clearTimeout(timer);
    };
  }, [core, props.tab, props.root, useView, canListChanges, linkNo, listTick]);

  const validFetched = fetched.tab === props.tab && fetched.root === props.root ? fetched : null;
  const fetchedReply = validFetched?.reply && validFetched.reply.root === props.root ? validFetched.reply : null;
  const hasData = useView ? true : fetchedReply !== null;
  const files = useView ? ft.changes : (fetchedReply?.files ?? []);
  const loading = useView ? ft.loading : (validFetched?.loading ?? false);
  const problem = useView ? ft.problem : (validFetched?.error ?? fetchedReply?.problem);
  const checkouts = ft?.checkouts ?? [];
  const branch = (useView ? checkouts.find((c) => c.path === props.root)?.git?.branch : fetchedReply?.branch) ?? checkouts.find((c) => c.path === props.root)?.git?.branch;
  const refreshList = () => setListTick((n) => n + 1);
  const runMutation = async <T extends { readonly end: string }>(work: () => Promise<T>): Promise<T> => {
    const ended = await work();
    if (ended.end === "ok" || ended.end === "done" || ended.end === "unknown") refreshList();
    return ended;
  };

  const stagedEntries = useMemo<ChangeEntry[]>(() => files.filter((r) => r.scope === "uncommitted" && (r.staged === "all" || r.staged === "partly")).map((row) => ({ row, staged: true })), [files]);
  const unstagedEntries = useMemo<ChangeEntry[]>(() => files.filter((r) => r.scope === "uncommitted" && (r.staged === "none" || r.staged === "partly")).map((row) => ({ row, staged: false })), [files]);
  const committedEntries = useMemo<ChangeEntry[]>(() => files.filter((r) => r.scope === "committed").map((row) => ({ row, staged: false })), [files]);
  const allEntries = useMemo(() => [...stagedEntries, ...unstagedEntries, ...committedEntries], [stagedEntries, unstagedEntries, committedEntries]);

  const [pickedKey, setPickedKey] = useState("");
  const [showQueue, setShowQueue] = useState(false);
  const [reviewRefresh, setReviewRefresh] = useState(0);

  useEffect(() => {
    setPickedKey("");
    setShowQueue(false);
  }, [props.tab, props.root]);

  const picked = allEntries.find((e) => entryKey(e) === pickedKey) ?? null;

  const selectEntry = (entry: ChangeEntry) => {
    setPickedKey(entryKey(entry));
    if (core.can("changes.select")) {
      const change: SelectedChange = { file: entry.row.file, scope: entry.row.scope, staged: entry.staged };
      const targetRoot = props.root;
      const reqGen = reviewWorkOf(core).getState().gen;
      const reqLink = core.shown.getState().link.no;
      void page.run("changes.select", { tab: props.tab, change }).then((ended) => {
        if (ended.end === "ok") setReviewedRoot(core, targetRoot, reqGen, reqLink);
      });
    }
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.isComposing || event.metaKey || event.ctrlKey || event.altKey) return;
    const tag = (event.target as HTMLElement | null)?.localName;
    if (tag === "input" || tag === "textarea") return;
    if ((event.key !== "j" && event.key !== "k") || !allEntries.length) return;
    event.preventDefault();
    const cur = allEntries.findIndex((e) => entryKey(e) === pickedKey);
    const nextIdx = event.key === "j"
      ? (cur < 0 ? 0 : Math.min(allEntries.length - 1, cur + 1))
      : (cur < 0 ? allEntries.length - 1 : Math.max(0, cur - 1));
    selectEntry(allEntries[nextIdx]);
  };

  const switchCheckout = async (path: FileArg) => {
    const reqGen = reviewWorkOf(core).getState().gen;
    const reqLink = core.shown.getState().link.no;
    const ended = await page.run("changes.open", { session: props.session, path });
    if (ended.end === "ok") {
      const shows = core.shown.getState().views.tabs?.[ended.reply.tab]?.shows;
      setReviewedRoot(core, shows?.kind === "changes" ? shows.root : path, reqGen, reqLink);
      if (core.can("tab.focus")) page.toSession(ended.reply.session, ended.reply.tab);
    }
  };

  const renderSection = (title: string, entries: readonly ChangeEntry[]) => {
    if (!entries.length) return null;
    return (
      <Section title={title} count={entries.length}>
        {entries.map((entry) => {
          const { row, staged } = entry;
          const [word, tone] = STATUS[row.file.state];
          const key = entryKey(entry);
          const sub = [row.staged === "partly" ? (staged ? "Partly staged · staged" : "Partly staged · unstaged") : "", countOf(row.added, "+"), countOf(row.removed, "−")].filter(Boolean).join("  ");
          return (
            <div key={key} class="flex items-center gap-1">
              <div class="min-w-0 flex-1">
                <Row
                  key={maySelect ? keyOf(["run", "changes.select", { tab: props.tab, change: { file: row.file, scope: row.scope, staged } }]) : key}
                  on={key === pickedKey}
                  title={row.file.path}
                  sub={sub || undefined}
                  end={<Badge tone={tone}>{word}</Badge>}
                  onClick={() => selectEntry(entry)}
                />
              </div>
              {row.scope === "uncommitted" && !staged && mayStage ? (
                <Press
                  key={keyOf(["run", "changes.stage", { tab: props.tab, file: row.file }])}
                  command="changes.stage"
                  intent="ghost"
                  label={`Stage ${row.file.path}`}
                  does={() => runMutation(() => page.run("changes.stage", { tab: props.tab, file: row.file }))}
                >
                  Stage
                </Press>
              ) : null}
              {row.scope === "uncommitted" && staged && mayUnstage ? (
                <Press
                  key={keyOf(["run", "changes.unstage", { tab: props.tab, file: row.file }])}
                  command="changes.unstage"
                  intent="ghost"
                  label={`Unstage ${row.file.path}`}
                  does={() => runMutation(() => page.run("changes.unstage", { tab: props.tab, file: row.file }))}
                >
                  Unstage
                </Press>
              ) : null}
            </div>
          );
        })}
      </Section>
    );
  };

  const detail = picked ? (
    <ChangeDetail
      key={`${props.tab}:${props.root}:${entryKey(picked)}`}
      tab={props.tab}
      root={props.root}
      session={props.session}
      entry={picked}
      selected={useView ? ft?.selected : undefined}
      diff={useView ? ft?.diff : undefined}
      mayStage={mayStage}
      mayUnstage={mayUnstage}
      mayOpenFile={mayOpenFile}
      mayComment={mayComment}
      onSwitchSide={(staged) => selectEntry({ row: picked.row, staged })}
      onBack={() => setPickedKey("")}
      onMutated={refreshList}
      onCommentAdded={() => setReviewRefresh((n) => n + 1)}
    />
  ) : null;

  if (isPhone && detail) {
    return <div class="flex min-h-0 flex-1 flex-col" role="region" aria-label="Changes" tabIndex={-1} onKeyDown={onKeyDown}>{detail}</div>;
  }

  return (
    <div class="flex min-h-0 flex-1" role="region" aria-label="Changes" tabIndex={-1} onKeyDown={onKeyDown}>
      <div class={cx("flex min-h-0 flex-col gap-4 overflow-y-auto p-2", detail ? "w-80 shrink-0 border-r border-subtle" : "flex-1")}>
        <div class="flex flex-wrap items-center justify-between gap-2 px-2">
          <span class="min-w-0 flex-1 truncate text-sm font-semibold text-secondary">{branch ? `On ${branch}` : named(props.root)}</span>
          {mayListComments ? (
            <Chip on={showQueue} onClick={() => setShowQueue(!showQueue)}>
              {unsentComments > 0 ? `Review Queue (${unsentComments})` : "Review Queue"}
            </Chip>
          ) : null}
        </div>

        {checkouts.length > 1 && mayOpenChanges ? (
          <div class="flex flex-wrap gap-1 px-2" role="group" aria-label="Changes checkout">
            {checkouts.map((wt) => {
              const isHere = wt.path === props.root;
              return (
                <Press
                  key={keyOf(["run", "changes.open", { session: props.session, path: wt.path }])}
                  command="changes.open"
                  intent={isHere ? "primary" : "plain"}
                  disabled={isHere}
                  does={() => switchCheckout(wt.path)}
                >
                  {wt.git?.branch || named(wt.path)}
                </Press>
              );
            })}
          </div>
        ) : null}

        {mayCommit ? <CommitForm tab={props.tab} root={props.root} hasStaged={stagedEntries.length > 0} onCommitted={refreshList} /> : null}

        {showQueue && mayListComments ? <ReviewQueue session={props.session} tab={props.tab} refreshKey={reviewRefresh} /> : null}

        {problem ? <Empty>{problem}</Empty> : null}
        {!hasData && !problem ? <Empty>{loading ? "Reading the changes…" : "Nothing is known of the changes yet."}</Empty> : null}
        {renderSection("Staged", stagedEntries)}
        {renderSection("Unstaged", unstagedEntries)}
        {renderSection("Committed on this branch", committedEntries)}
        {hasData && !files.length && !problem ? <Empty>{loading ? "Reading the changes…" : "No changes."}</Empty> : null}
      </div>
      {detail}
    </div>
  );
}

/** Commit form bound to one checkout root so switching checkouts while a commit is in flight never crosses messages or answers. */
function CommitForm(props: { readonly tab: TabId; readonly root: FileArg; readonly hasStaged: boolean; readonly onCommitted: () => void }) {
  const page = usePage(), { core } = page;
  const kept = useStore(reviewWorkOf(core), (s) => s.commits.get(props.root));
  const draft: CommitDraft = kept ?? { root: props.root, text: "", isSending: false, error: null };
  const trimmed = draft.text.trim();

  const submit = async () => {
    if (!trimmed || draft.isSending) return;
    const submittedRoot = props.root;
    const submittedTab = props.tab;
    const reqGen = reviewWorkOf(core).getState().gen;
    const sending: CommitDraft = { root: submittedRoot, text: draft.text, isSending: true, error: null };
    setCommitDraft(core, submittedRoot, sending);
    const ended = await core.run("changes.commit", { tab: submittedTab, message: trimmed });
    if (reviewWorkOf(core).getState().gen !== reqGen) return;
    const current = reviewWorkOf(core).getState().commits.get(submittedRoot);
    if (ended.end === "ok") {
      if (current === sending) setCommitDraft(core, submittedRoot, null);
      props.onCommitted();
      page.says(`Committed in ${named(submittedRoot)}.`);
    } else {
      const msg = words(ended) ?? "Commit failed.";
      if (current === sending) setCommitDraft(core, submittedRoot, { ...sending, isSending: false, error: msg });
      if (ended.end === "done" || ended.end === "unknown") props.onCommitted();
      page.says(`Commit in ${named(submittedRoot)} failed: ${msg}`, true);
    }
  };

  return (
    <form class="flex flex-col gap-2 px-1" onSubmit={(e) => (e.preventDefault(), void submit())}>
      <div class="flex gap-2">
        <input
          class={FIELD}
          aria-label="Commit message"
          placeholder={props.hasStaged ? "Commit message…" : "Stage files to commit…"}
          value={draft.text}
          readOnly={draft.isSending}
          onInput={(e) => setCommitDraft(core, props.root, { ...draft, text: e.currentTarget.value, error: null })}
        />
        <Press
          key={`${keyOf(["run", "changes.commit", { tab: props.tab, message: trimmed }])} ${props.root}`}
          command="changes.commit"
          intent="primary"
          disabled={!trimmed || draft.isSending}
          does={submit}
        >
          Commit
        </Press>
      </div>
      {draft.error ? <p class="px-1 text-sm text-danger" role="alert">{draft.error}</p> : null}
    </form>
  );
}

function ChangeDetail(props: {
  readonly tab: TabId;
  readonly root: FileArg;
  readonly session: SessionId;
  readonly entry: ChangeEntry;
  readonly selected: SelectedChange | undefined;
  readonly diff: { readonly text: string; readonly loading: boolean; readonly note?: string } | undefined;
  readonly mayStage: boolean;
  readonly mayUnstage: boolean;
  readonly mayOpenFile: boolean;
  readonly mayComment: boolean;
  readonly onSwitchSide: (staged: boolean) => void;
  readonly onBack: () => void;
  readonly onMutated: () => void;
  readonly onCommentAdded: () => void;
}) {
  const page = usePage(), { core } = page, { row, staged } = props.entry;
  const isDeleted = row.file.state === "deleted";
  // Only an untracked file may show its disk text in place of a missing diff (never staged, added, modified, or committed).
  const isUntrackedOnly = row.file.state === "untracked" && row.staged === "none" && row.scope === "uncommitted";
  const isSelected = sameSelected(props.selected, props.entry);
  const filePath = joinPath(props.root, row.file.path);
  const openLine = isSelected && props.diff && !props.diff.loading ? firstHunkLine(props.diff.text) : undefined;
  const openArgs = { path: filePath, session: props.session, ...(openLine ? { line: openLine } : {}) };

  const commentKey = commentDraftKey(props.session, props.tab, props.root, row.file.path);
  const pickedLine = useStore(reviewWorkOf(core), (s) => {
    const t = s.comments.get(commentKey)?.target;
    return t && t.diffText === (props.diff?.text ?? "") ? { side: t.side, line: t.line } : null;
  });

  const onLine = props.mayComment && isSelected && props.diff
    ? (pick: LinePick) => pickDiffLine(core, props.session, props.root, props.tab, row.file.path, props.diff!.text, pick)
    : undefined;

  const runMut = async <T extends { readonly end: string }>(work: () => Promise<T>): Promise<T> => {
    const ended = await work();
    if (ended.end === "ok" || ended.end === "done" || ended.end === "unknown") props.onMutated();
    return ended;
  };

  const hunkAction = row.scope === "uncommitted" && !staged && props.mayStage
    ? (hunk: string, rev: number) => (
      <Press
        key={`${rev}:${keyOf(["run", "changes.stage", { tab: props.tab, file: row.file, hunk }])}`}
        command="changes.stage"
        intent="ghost"
        label={`Stage hunk ${hunk}`}
        does={() => runMut(() => page.run("changes.stage", { tab: props.tab, file: row.file, hunk }))}
      >
        Stage hunk
      </Press>
    )
    : row.scope === "uncommitted" && staged && props.mayUnstage
      ? (hunk: string, rev: number) => (
        <Press
          key={`${rev}:${keyOf(["run", "changes.unstage", { tab: props.tab, file: row.file, hunk }])}`}
          command="changes.unstage"
          intent="ghost"
          label={`Unstage hunk ${hunk}`}
          does={() => runMut(() => page.run("changes.unstage", { tab: props.tab, file: row.file, hunk }))}
        >
          Unstage hunk
        </Press>
      )
      : undefined;

  return (
    <div class="flex min-h-0 min-w-0 flex-1 flex-col">
      <div class="flex flex-wrap items-center gap-1 border-b border-subtle p-1">
        <Button intent="ghost" icon="back" label="Back to the list" onClick={props.onBack} />
        <span class="min-w-0 flex-1 truncate text-md font-semibold">{row.file.path}</span>
        {row.staged === "partly" && row.scope === "uncommitted" ? (
          <div class="flex gap-1" role="group" aria-label="Partly staged diff">
            <Chip on={staged} onClick={() => props.onSwitchSide(true)}>Staged</Chip>
            <Chip on={!staged} onClick={() => props.onSwitchSide(false)}>Unstaged</Chip>
          </div>
        ) : null}
        {row.scope === "uncommitted" && !staged && props.mayStage ? (
          <Press key={keyOf(["run", "changes.stage", { tab: props.tab, file: row.file }])} command="changes.stage" does={() => runMut(() => page.run("changes.stage", { tab: props.tab, file: row.file }))}>Stage</Press>
        ) : null}
        {row.scope === "uncommitted" && staged && props.mayUnstage ? (
          <Press key={keyOf(["run", "changes.unstage", { tab: props.tab, file: row.file }])} command="changes.unstage" does={() => runMut(() => page.run("changes.unstage", { tab: props.tab, file: row.file }))}>Unstage</Press>
        ) : null}
        {!isDeleted && props.mayOpenFile ? (
          <Press
            key={keyOf(["run", "file.open", openArgs])}
            command="file.open"
            does={() => page.run("file.open", openArgs)}
          >
            Open file
          </Press>
        ) : null}
      </div>

      <div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-2">
        {isSelected && props.diff && !props.diff.loading ? (
          <LineCommentBox root={props.root} tab={props.tab} session={props.session} path={row.file.path} diffText={props.diff.text} onAdded={props.onCommentAdded} />
        ) : null}
        {row.binary ? <Empty>A binary file: there is no text to compare.</Empty>
          : row.credential ? <Empty>Credential file: hidden in a browser.</Empty>
          : isSelected && props.diff?.loading ? <Empty>Reading the diff…</Empty>
          : isSelected && props.diff !== undefined ? (
            <>
              {props.diff.note ? <Empty>{props.diff.note}</Empty> : null}
              <DiffView text={props.diff.text} onLine={onLine} picked={pickedLine} hunkAction={hunkAction} />
            </>
          )
          : isUntrackedOnly ? <UntrackedDiff core={core} path={filePath} name={row.file.path} />
          : <Empty>{isDeleted ? "This file was deleted. Its old text shows in Deckhand's own window." : "This Deckhand does not send this file's diff to a browser yet. Open the file to read it as it is now."}</Empty>}
      </div>
    </div>
  );
}

/** An untracked file that git does not have yet: every line is shown as added. */
function UntrackedDiff({ core, path, name }: { core: Core; path: FileArg; name: string }) {
  const isPaired = useStore(core.shown, (s) => s.welcome !== null);
  const docs = Documents.get(core);
  useStore(docs.all, (it) => it);
  const opened = useMemo(() => docs.reads(path), [docs, path, isPaired]);
  const file = opened.now;
  const layers = useStore(file.state, (s) => s.layers);
  const problem = useStore(file.state, says);
  useLayoutEffect(() => file.enters(null, false), [file]);
  if (problem) return <Empty>{problem}</Empty>;
  if (!layers) return <Empty>Opening…</Empty>;
  const raw = shown(layers.text);
  const text = raw.endsWith("\n") ? raw.slice(0, -1) : raw;
  const lines = text ? text.split("\n").map((t, i) => ({ op: "+" as const, text: t, a: 0, b: i + 1 })) : [];
  return <DiffView files={[{ path: name, lines }]} />;
}
