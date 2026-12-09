// The Changes tab (src/ui_changes.odin): a header (the branch against the default branch,
// Refresh, Ask pi to review), the commit row, the last action's outcome; below, the file list
// (scope and status headers, rows with the status letter, the name, +/- counts and a staged
// dot) and the selected file's bar (↑ ↓, its path, Split or Unified, Open in editor, Stage,
// Unstage, Discard…) over its diff: unified, or the old file beside the new one.
// The core keeps the tab's view for a browser (src/core/web_changes.odin): the list and the
// selection in webchg:<tab>, the diff in webdiff:<tab>. Selecting is changes_select; the actions
// are the window's own commands (Discard asks in the confirmation bar).

import { useEffect, useRef, useState } from "preact/hooks";
import type { OpenSession, Tab } from "../state.ts";
import { useApp, wished, type App } from "./ctx.ts";
import { Icon } from "./icons.tsx";
import { reviewPrompt } from "./review.ts";
import { defaultDiffWrap, detectDiffSwipe, firstHunkLine, joinCheckoutPath, loadDiffMode, saveDiffMode, splitDiffRows, splitGutterDigits, stagedLabel, type DiffMode } from "./reading.ts";

interface ChangeFile {
  path: string;
  old_path?: string;
  status: string; // M A D R U untracked
  scope: "uncommitted" | "committed";
  staged?: "none" | "partly" | "all";
  added?: number;
  removed?: number;
  binary?: boolean;
  credential?: boolean;
}
interface ChangesList {
  root: string;
  loading: boolean;
  branch: string;
  default_branch: string;
  ahead: number;
  truncated?: boolean;
  error?: string;
  files: ChangeFile[];
}
interface ChangesSec {
  list: ChangesList | null;
  sel: { path: string; scope: string; status: string };
  busy: string;
  notice: string;
  notice_err: boolean;
}
interface DiffSec {
  path: string;
  text: string;
  lines: number;
  shown: number;
  cut: boolean;
  loading: boolean;
  msg: string;
}

const STATUS_NAME: Record<string, string> = { M: "Modified", A: "Added", D: "Deleted", R: "Renamed", U: "Conflicted", untracked: "Untracked" };
const ORDER = ["M", "A", "D", "R", "U", "untracked"];
const letter = (s: string) => (s === "untracked" ? "?" : s);

type Row = { head: string; scope?: boolean } | { file: ChangeFile };

function rows(l: ChangesList): Row[] {
  const out: Row[] = [];
  for (const scope of ["uncommitted", "committed"] as const) {
    const fs = l.files.filter((f) => f.scope === scope);
    if (!fs.length) continue;
    const on = l.branch || "this commit";
    out.push({ head: scope === "uncommitted" ? `Uncommitted · ${fs.length}` : `On ${on}, not on ${l.default_branch} · ${l.ahead} ${l.ahead === 1 ? "commit" : "commits"}`, scope: true });
    for (const st of ORDER) {
      const g = fs.filter((f) => f.status === st);
      if (!g.length) continue;
      out.push({ head: `${STATUS_NAME[st]} · ${g.length}` });
      for (const f of g) out.push({ file: f });
    }
  }
  return out;
}

const same = (f: ChangeFile, sel: { path: string; scope: string; status: string }) => f.path === sel.path && f.scope === sel.scope && f.status === sel.status;
const baseName = (path: string) => path.slice(path.lastIndexOf("/") + 1);

export function ChangesView({ s, tab, phone }: { s: OpenSession; tab: Tab; phone?: boolean }) {
  const app = useApp();
  const isPhone = phone ?? app.phone;
  const { store } = app;
  const sec: ChangesSec | undefined = store.sections.get("webchg:" + tab.id);
  const diff: DiffSec | undefined = store.sections.get("webdiff:" + tab.id);
  const l = sec?.list;
  // the selection drawn at once, the core's confirms it
  const selKey = `chsel:${tab.id}`;
  const coreSel = sec?.sel ?? { path: "", scope: "uncommitted", status: "" };
  const sel = wished(selKey, coreSel, (a, b) => a.path === b.path && a.scope === b.scope && a.status === b.status);
  const all = l ? rows(l) : [];
  const files = all.filter((r): r is { file: ChangeFile } => "file" in r).map((r) => r.file);
  const activeIndex = files.findIndex((x) => same(x, sel));
  const f = activeIndex >= 0 ? files[activeIndex] : undefined;
  const [wrap, setWrap] = useState(() => defaultDiffWrap(isPhone));
  const [mode, setMode] = useState<DiffMode>(() => loadDiffMode());
  const [sheetOpen, setSheetOpen] = useState(false);
  const [commitOpen, setCommitOpen] = useState(false);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  useEffect(() => {
    setWrap(defaultDiffWrap(isPhone));
  }, [isPhone]);
  useEffect(() => {
    setConfirmDiscard(false);
  }, [sel.path, sel.scope, sel.status]);
  useEffect(() => {
    if (!sheetOpen) return;
    const onEsc = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        setSheetOpen(false);
      }
    };
    window.addEventListener("keydown", onEsc);
    return () => window.removeEventListener("keydown", onEsc);
  }, [sheetOpen]);

  const select = (x: ChangeFile) => {
    app.wish(selKey, { path: x.path, scope: x.scope, status: x.status });
    app.run({ type: "changes_select", tab_id: tab.id, path: x.path, scope: x.scope, status: x.status });
  };
  const step = (d: number) => {
    const i = files.findIndex((x) => same(x, sel));
    const n = files[Math.max(0, Math.min(files.length - 1, (i < 0 ? -1 : i) + d))];
    if (n && !same(n, sel)) select(n);
  };
  const busy = sec?.busy ?? "";
  const notice = busy || sec?.notice || "";
  const list = useRef<HTMLDivElement>(null);
  // j/k and ↑/↓ in the list
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "j" || e.key === "ArrowDown") (step(1), e.preventDefault());
    else if (e.key === "k" || e.key === "ArrowUp") (step(-1), e.preventDefault());
  };

  if (isPhone) {
    const fileLabel = f ? baseName(f.path) : files.length ? "Pick a file" : l?.loading ? "Reading…" : "No changes";
    const countLabel = files.length ? `(${activeIndex >= 0 ? activeIndex + 1 : 0}/${files.length})` : "";
    const canPrev = files.length > 1 && activeIndex > 0;
    const canNext = files.length > 0 && (activeIndex < 0 || activeIndex < files.length - 1);
    const canOpen = !!f && !!l?.root && f.status !== "D";
    return (
      <div class="changes changes-phone">
        <div class="ch-phone-bar">
          <button
            type="button"
            class="icon-btn ch-phone-nav"
            aria-label="Previous file"
            disabled={!canPrev}
            onClick={() => step(-1)}
          >
            ‹
          </button>
          <button
            type="button"
            class="ch-phone-picker"
            aria-haspopup="dialog"
            aria-expanded={sheetOpen ? "true" : "false"}
            onClick={() => setSheetOpen(true)}
          >
            {f ? <span class={"ch-letter st-" + (f.status === "untracked" ? "q" : f.status)}>{letter(f.status)}</span> : null}
            <span class="ch-phone-name">{fileLabel}</span>
            {countLabel ? <span class="ch-phone-count">{countLabel}</span> : null}
            <Icon name="chevron-down" size={14} class="muted ch-phone-caret" />
          </button>
          <button
            type="button"
            class="icon-btn ch-phone-nav"
            aria-label="Next file"
            disabled={!canNext}
            onClick={() => step(1)}
          >
            ›
          </button>
          <button
            type="button"
            class={"btn ch-phone-toggle" + (wrap ? " on" : "")}
            aria-pressed={wrap ? "true" : "false"}
            onClick={() => setWrap((w) => !w)}
          >
            Wrap
          </button>
          <button
            type="button"
            class={"btn ch-phone-toggle" + (commitOpen ? " on" : "")}
            aria-pressed={commitOpen ? "true" : "false"}
            onClick={() => setCommitOpen((o) => !o)}
          >
            Commit
          </button>
        </div>
        {commitOpen ? (
          <div class="ch-phone-commit">
            <CommitRow tab={tab} busy={!!busy} phone />
          </div>
        ) : null}
        {notice ? (
          <div class={"ch-notice" + (sec?.notice_err && !busy ? " err" : "")}>
            <span class={"chip-dot " + (sec?.notice_err && !busy ? "error" : busy ? "running" : "done")} />
            <span>{notice}</span>
          </div>
        ) : null}
        <div class="ch-phone-main">
          {!l || (l.loading && !l.files.length) ? (
            <Empty title="Reading the changes…" text="git status runs" />
          ) : l.error ? (
            <div class="ch-phone-empty">
              <Empty title="Could not read the changes" text={l.error} />
              <button type="button" class="btn ch-phone-action" onClick={() => app.run({ type: "changes_select", tab_id: tab.id, refresh: true })}>Refresh</button>
            </div>
          ) : !all.length ? (
            <div class="ch-phone-empty">
              <Empty title="No changes" text={l.default_branch && l.branch !== l.default_branch ? `Nothing uncommitted, nothing ahead of ${l.default_branch}` : "Nothing uncommitted"} />
              <button type="button" class="btn ch-phone-action" onClick={() => app.run({ type: "changes_select", tab_id: tab.id, refresh: true })}>Refresh</button>
            </div>
          ) : (
            <DiffView tab={tab} d={diff} sel={sel} file={f} wrap={wrap} phone onSwipeStep={step} />
          )}
        </div>
        {f ? (
          <div class="ch-phone-actions">
            {confirmDiscard && f.scope === "uncommitted" ? (
              <>
                <span class="ch-phone-confirm-msg">Discard {baseName(f.path)}?</span>
                <span class="spacer" />
                <button type="button" class="btn ch-phone-action" onClick={() => setConfirmDiscard(false)}>Cancel</button>
                <button
                  type="button"
                  class="btn danger ch-phone-action"
                  disabled={!!busy}
                  onClick={() => {
                    setConfirmDiscard(false);
                    app.run({ type: "changes_discard", tab_id: tab.id, path: f.path, status: f.status });
                  }}
                >
                  Confirm discard
                </button>
              </>
            ) : (
              <>
                {f.scope === "uncommitted" ? (
                  <>
                    {f.staged !== "all" ? (
                      <button
                        type="button"
                        class="btn ch-phone-action primary"
                        disabled={!!busy}
                        onClick={() => app.run({ type: "changes_stage", tab_id: tab.id, path: f.path, status: f.status })}
                      >
                        Stage
                      </button>
                    ) : null}
                    {f.staged && f.staged !== "none" ? (
                      <button
                        type="button"
                        class="btn ch-phone-action"
                        disabled={!!busy}
                        onClick={() => app.run({ type: "changes_unstage", tab_id: tab.id, path: f.path, status: f.status })}
                      >
                        Unstage
                      </button>
                    ) : null}
                    <button
                      type="button"
                      class="btn danger ch-phone-action"
                      disabled={!!busy}
                      onClick={() => setConfirmDiscard(true)}
                    >
                      Discard
                    </button>
                  </>
                ) : (
                  <ReviewButton s={s} list={l} cls="btn ch-phone-action" />
                )}
                <span class="spacer" />
                <button
                  type="button"
                  class="btn ch-phone-action"
                  disabled={!canOpen}
                  onClick={() => l?.root && app.run({ type: "show_file", path: joinCheckoutPath(l.root, f.path), session: s.id })}
                >
                  Open
                </button>
              </>
            )}
          </div>
        ) : null}
        {sheetOpen ? (
          <div class="scrim ch-phone-sheet-scrim" onMouseDown={() => setSheetOpen(false)} onClick={() => setSheetOpen(false)}>
            <div class="sheet bottom ch-phone-sheet" role="dialog" aria-label="Changed files" onMouseDown={(e) => e.stopPropagation()} onClick={(e) => e.stopPropagation()}>
              <div class="ch-phone-sheet-head">
                <Icon name="branch" size={14} class="muted" />
                <span class="ch-branch">{l ? branchText(l) : "Changes"}</span>
                <span class="spacer" />
                <button type="button" class="icon-btn ch-phone-nav" aria-label="Close" onClick={() => setSheetOpen(false)}>
                  <Icon name="close" size={16} />
                </button>
              </div>
              <div class="ch-phone-sheet-tools">
                <button
                  type="button"
                  class="btn ch-phone-action"
                  onClick={() => app.run({ type: "changes_select", tab_id: tab.id, refresh: true })}
                >
                  {l?.loading ? "Refreshing…" : "Refresh"}
                </button>
                <ReviewButton s={s} list={l} cls="btn ch-phone-action" />
              </div>
              <div class="ch-phone-sheet-list">
                {!l || (l.loading && !l.files.length) ? (
                  <Empty title="Reading the changes…" text="git status runs" />
                ) : l.error ? (
                  <Empty title="Could not read the changes" text={l.error} />
                ) : !all.length ? (
                  <Empty title="No changes" text={l.default_branch && l.branch !== l.default_branch ? `Nothing uncommitted, nothing ahead of ${l.default_branch}` : "Nothing uncommitted"} />
                ) : (
                  all.map((r) =>
                    "head" in r ? (
                      <div class={"ch-head" + (r.scope ? " scope" : "")}>{r.head}</div>
                    ) : (
                      <FileRow
                        f={r.file}
                        on={same(r.file, sel)}
                        phone
                        pick={() => {
                          select(r.file);
                          setSheetOpen(false);
                        }}
                      />
                    ),
                  )
                )}
                {l?.truncated ? <div class="ch-head">More files than shown</div> : null}
              </div>
            </div>
          </div>
        ) : null}
      </div>
    );
  }

  return (
    <div class="changes">
      <div class="ch-bar">
        <Icon name="branch" size={14} class="muted" />
        <span class="ch-branch">{l ? branchText(l) : "…"}</span>
        <span class="ch-root muted-text">{l ? shortRoot(app, l.root) : ""}</span>
        <span class="spacer" />
        {l?.loading ? <span class="muted-text small">Refreshing…</span> : null}
        <button type="button" class="btn small" onClick={() => app.run({ type: "changes_select", tab_id: tab.id, refresh: true })}>Refresh</button>
        <ReviewButton s={s} list={l} />
      </div>
      <CommitRow tab={tab} busy={!!busy} />
      {notice ? (
        <div class={"ch-notice" + (sec?.notice_err && !busy ? " err" : "")}>
          <span class={"chip-dot " + (sec?.notice_err && !busy ? "error" : busy ? "running" : "done")} />
          <span>{notice}</span>
        </div>
      ) : null}
      <div class="ch-body">
        <div class="ch-list" ref={list} tabIndex={0} onKeyDown={onKey}>
          {!l || (l.loading && !l.files.length) ? (
            <Empty title="Reading the changes…" text="git status runs" />
          ) : l.error ? (
            <Empty title="Could not read the changes" text={l.error} />
          ) : !all.length ? (
            <Empty title="No changes" text={l.default_branch && l.branch !== l.default_branch ? `Nothing uncommitted, nothing ahead of ${l.default_branch}` : "Nothing uncommitted"} />
          ) : (
            all.map((r) =>
              "head" in r ? (
                <div class={"ch-head" + (r.scope ? " scope" : "")}>{r.head}</div>
              ) : (
                <FileRow f={r.file} on={same(r.file, sel)} pick={() => select(r.file)} />
              ),
            )
          )}
          {l?.truncated ? <div class="ch-head">More files than shown</div> : null}
        </div>
        <div class="ch-right">
          <div class="ch-file-bar">
            <button type="button" class="icon-btn small" title="Previous file (K)" onClick={() => step(-1)}><Icon name="arrow-up" size={14} /></button>
            <button type="button" class="icon-btn small" title="Next file (J)" onClick={() => step(1)}><Icon name="arrow-down" size={14} /></button>
            <span class="ch-path">{f ? f.path + (f.old_path ? ` ← ${f.old_path}` : "") : ""}</span>
            <span class="spacer" />
            <div class="segmented small ch-mode" role="radiogroup" aria-label="Diff layout">
              {(["unified", "split"] as const).map((m) => (
                <button type="button" role="radio" aria-checked={mode === m ? "true" : "false"} class={mode === m ? "on" : ""} title={m === "split" ? "Side by side: the old file beside the new one" : "Unified: one column, removed and added lines in order"} onClick={() => setMode(saveDiffMode(m))}>
                  {m === "split" ? "Split" : "Unified"}
                </button>
              ))}
            </div>
            {f ? (
              <button
                type="button"
                class="btn small"
                disabled={!l?.root || f.status === "D"}
                title={f.status === "D" ? "This file was deleted: there is nothing to open" : "Open the file in an editor tab, at its first change"}
                onClick={() => {
                  if (!l?.root) return;
                  const line = diff && diff.path === f.path ? firstHunkLine(diff.text) : 0;
                  // show_file, as the Files tree and the phone's Open: open_file is the window's (no_window to a browser)
                  app.run({ type: "show_file", path: joinCheckoutPath(l.root, f.path), session: s.id, ...(line ? { line } : {}) });
                }}
              >
                Open in editor
              </button>
            ) : null}
            {f && f.scope === "uncommitted" ? (
              <>
                <button type="button" class="btn small" disabled={!!busy || f.staged === "all"} title="Stage this file (git add)" onClick={() => app.run({ type: "changes_stage", tab_id: tab.id, path: f.path, status: f.status })}>Stage</button>
                <button type="button" class="btn small" disabled={!!busy || !f.staged || f.staged === "none"} title="Unstage this file" onClick={() => app.run({ type: "changes_unstage", tab_id: tab.id, path: f.path, status: f.status })}>Unstage</button>
                <button type="button" class="btn small danger" disabled={!!busy} title="Discard this file's uncommitted changes (asks first)" onClick={() => app.run({ type: "changes_discard", tab_id: tab.id, path: f.path, status: f.status })}>Discard…</button>
              </>
            ) : null}
          </div>
          <DiffView tab={tab} d={diff} sel={sel} split={mode === "split"} />
        </div>
      </div>
    </div>
  );
}

function FileRow({ f, on, pick, phone = false }: { f: ChangeFile; on: boolean; pick: () => void; phone?: boolean }) {
  const name = baseName(f.path);
  const dir = f.path.slice(0, f.path.length - name.length).replace(/\/$/, "");
  return (
    <div class={"row ch-row" + (on ? " current" : "")} role="button" tabIndex={-1} onClick={pick}>
      <span class={"ch-letter st-" + (f.status === "untracked" ? "q" : f.status)}>{letter(f.status)}</span>
      <span class="title">{name}</span>
      {dir ? <span class="ch-dir">{dir}</span> : null}
      <span class="spacer" />
      {f.binary ? <span class="ch-count">bin</span> : f.added !== undefined ? <span class="ch-count add">+{f.added}</span> : null}
      {!f.binary && f.removed ? <span class="ch-count del">−{f.removed}</span> : null}
      {phone && f.scope === "uncommitted" ? (
        <span class={"ch-staged-pill" + (f.staged === "all" ? " staged" : f.staged === "partly" ? " partly" : "")}>
          {stagedLabel(f.staged)}
        </span>
      ) : f.staged && f.staged !== "none" ? (
        <span class={"ch-staged" + (f.staged === "partly" ? " partly" : "")} title={f.staged === "all" ? "Staged" : "Partly staged"} />
      ) : null}
    </div>
  );
}

// The diff: hunks with their lines coloured; a message instead when there is none to show.
function DiffView({
  tab,
  d,
  sel,
  file,
  wrap = false,
  phone = false,
  split = false,
  onSwipeStep,
}: {
  tab: Tab;
  d?: DiffSec;
  sel: { path: string };
  file?: ChangeFile;
  wrap?: boolean;
  phone?: boolean;
  split?: boolean; // the desktop's side-by-side layout
  onSwipeStep?: (dir: -1 | 1) => void;
}) {
  const app = useApp();
  const box = useRef<HTMLDivElement>(null);
  const wrapRef = useRef(wrap);
  wrapRef.current = wrap;
  const swipeRef = useRef(onSwipeStep);
  swipeRef.current = onSwipeStep;

  useEffect(() => {
    if (box.current) {
      box.current.scrollTop = 0;
      box.current.scrollLeft = 0;
    }
  }, [sel.path]);

  useEffect(() => {
    const el = box.current;
    if (!el || !phone || !swipeRef.current) return;
    let touch: { x: number; y: number; t: number; sl: number; maxSl: number } | null = null;
    const start = (e: TouchEvent) => {
      if (e.touches.length !== 1) {
        touch = null;
        return;
      }
      const p = e.touches[0];
      const sl = el.scrollLeft || 0;
      const maxSl = Math.max(0, (el.scrollWidth || 0) - (el.clientWidth || 0));
      touch = { x: p.clientX, y: p.clientY, t: performance.now(), sl, maxSl };
    };
    const move = (e: TouchEvent) => {
      if (e.touches.length !== 1) touch = null;
    };
    const end = (e: TouchEvent) => {
      const cur = touch;
      touch = null;
      if (!cur || !swipeRef.current) return;
      const p = e.changedTouches[0];
      if (!p) return;
      const hasSel = typeof document !== "undefined" && !!(document.getSelection?.()?.toString());
      const dir = detectDiffSwipe({
        startX: cur.x,
        startY: cur.y,
        endX: p.clientX,
        endY: p.clientY,
        elapsedMs: performance.now() - cur.t,
        wrapped: wrapRef.current,
        startScrollLeft: cur.sl,
        endScrollLeft: el.scrollLeft || 0,
        maxScrollLeft: cur.maxSl,
        hasSelection: hasSel,
      });
      if (dir !== 0) swipeRef.current(dir);
    };
    const cancel = () => {
      touch = null;
    };
    el.addEventListener("touchstart", start, { passive: true });
    el.addEventListener("touchmove", move, { passive: true });
    el.addEventListener("touchend", end, { passive: true });
    el.addEventListener("touchcancel", cancel, { passive: true });
    return () => {
      el.removeEventListener("touchstart", start);
      el.removeEventListener("touchmove", move);
      el.removeEventListener("touchend", end);
      el.removeEventListener("touchcancel", cancel);
    };
  }, [phone, !!onSwipeStep]);

  if (!d || d.path !== sel.path || (d.loading && !d.text)) {
    return (
      <div class="ch-diff" ref={box}>
        <div class="ch-msg muted-text">{sel.path ? "Reading the diff…" : phone ? "Tap the file header to pick a file" : "Pick a file on the left"}</div>
      </div>
    );
  }
  if (!d.text) {
    return (
      <div class="ch-diff" ref={box}>
        <div class="ch-msg">
          <div>{d.msg || "No content changes"}</div>
          {d.path ? <div class="muted-text small">{d.path}</div> : null}
        </div>
      </div>
    );
  }
  const lines = d.text.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  const more = d.lines > d.shown && !d.cut;
  const sideBySide = split && !phone ? splitDiffRows(d.text) : null;
  return (
    <div class="ch-diff" ref={box}>
      {phone && file ? (
        <div class="ch-phone-subpath">
          <span class="ch-path">{file.path + (file.old_path ? ` ← ${file.old_path}` : "")}</span>
          <span class="spacer" />
          {file.binary ? <span class="ch-count">bin</span> : file.added !== undefined ? <span class="ch-count add">+{file.added}</span> : null}
          {!file.binary && file.removed ? <span class="ch-count del">−{file.removed}</span> : null}
          {file.scope === "uncommitted" ? (
            <span class={"ch-staged-pill" + (file.staged === "all" ? " staged" : file.staged === "partly" ? " partly" : "")}>
              {stagedLabel(file.staged)}
            </span>
          ) : null}
        </div>
      ) : null}
      {sideBySide ? (
        // one gutter width for the whole diff (its widest line number, and the cell's 14px of padding)
        <div class="diff-split" role="table" aria-label="Side by side diff" style={{ "--ds-gutter": `calc(${splitGutterDigits(sideBySide)}ch + 14px)` }}>
          {sideBySide.map((r) =>
            "hunk" in r ? (
              <div class="ds-hunk" role="row">
                {r.hunk}
              </div>
            ) : (
              <div class="ds-row" role="row">
                <span class={"ds-num" + (r.left?.del ? " del" : "")}>{r.left ? r.left.n : ""}</span>
                <span class={"ds-cell" + (r.left ? (r.left.del ? " del" : "") : " none")} role="cell">
                  {r.left ? r.left.text || " " : ""}
                </span>
                <span class={"ds-num" + (r.right?.add ? " add" : "")}>{r.right ? r.right.n : ""}</span>
                <span class={"ds-cell" + (r.right ? (r.right.add ? " add" : "") : " none")} role="cell">
                  {r.right ? r.right.text || " " : ""}
                </span>
              </div>
            ),
          )}
        </div>
      ) : (
        <pre class={"diff-text" + (wrap ? " wrapped" : "")}>
          {lines.map((ln) => (
            <div class={"dl" + (ln.startsWith("@@") ? " hunk" : ln[0] === "+" ? " add" : ln[0] === "-" ? " del" : "")}>{ln || " "}</div>
          ))}
        </pre>
      )}
      {more ? (
        <button type="button" class={"btn ch-more" + (phone ? " ch-phone-action" : " small")} onClick={() => app.run({ type: "changes_select", tab_id: tab.id, more: true })}>
          Show more ({d.lines - d.shown} more lines)
        </button>
      ) : d.cut ? (
        <div class="ch-msg muted-text small">Cut here: the rest of this diff is too large to show in a browser</div>
      ) : null}
    </div>
  );
}

function CommitRow({ tab, busy, phone = false }: { tab: Tab; busy: boolean; phone?: boolean }) {
  const app = useApp();
  const [msg, setMsg] = useState("");
  const commit = async () => {
    if (!msg.trim() || busy) return;
    const r = await app.run({ type: "changes_commit", tab_id: tab.id, message: msg });
    if (r.ok) setMsg("");
  };
  return (
    <div class="ch-commit">
      <input
        type="text"
        class="field"
        placeholder="Commit message for the staged files"
        value={msg}
        spellcheck={false}
        onInput={(e) => setMsg((e.target as HTMLInputElement).value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") (e.preventDefault(), commit());
          if (e.key === "Escape") (e.target as HTMLInputElement).blur();
        }}
      />
      <button type="button" class={"btn primary" + (phone ? " ch-phone-action" : " small")} disabled={busy || !msg.trim()} title="Commit the staged files (your git hooks run)" onClick={commit}>
        Commit
      </button>
    </div>
  );
}

// "Ask pi to review" (the session's pi, or its Claude): the window's prompt, as it sends it.
function ReviewButton({ s, list, cls = "btn small" }: { s: OpenSession; list: ChangesList | null | undefined; cls?: string }) {
  const app = useApp();
  const tabs = app.store.tabs(s.id);
  const claude = s.agent === "claude";
  const main = claude ? tabs[0] : tabs.find((t) => t.kind && "pi_tab" in t.kind);
  const k = main?.kind ? ("copilot_tab" in main.kind ? "Copilot" : "agy_tab" in main.kind ? "Antigravity" : main.kind.claude_tab?.codex ? "Codex" : "Claude") : "Claude";
  const word = claude ? k : "pi";
  let why = "";
  if (!main || main.status !== "running") why = `this session's ${word} is not running`;
  else if (!claude && main.waiting) why = "pi is waiting for you";
  return (
    <button
      type="button"
      class={cls}
      disabled={!!why || !list}
      title={why || `Ask this session's ${word} to review these changes`}
      onClick={() => {
        if (!main || !list) return;
        app.run({ type: claude ? "claude_prompt" : "pi_prompt", tab_id: main.id, text: reviewPrompt(list) });
        app.toast(`Asked ${word} to review`);
      }}
    >
      Ask {word} to review
    </button>
  );
}

// src/ui_changes.odin branch_text
function branchText(l: ChangesList): string {
  const b = l.branch || "detached HEAD";
  if (!l.default_branch || l.branch === l.default_branch) return b;
  if (l.ahead > 0) return `${b} → ${l.default_branch} · ${l.ahead} ${l.ahead === 1 ? "commit" : "commits"} ahead`;
  return `${b} → ${l.default_branch}`;
}

// The checkout's folder as the window shows it (~/…): the home folder from a project's label.
function shortRoot(app: App, root: string): string {
  for (const p of app.store.projects) {
    if (!p.label?.startsWith("~/") || !p.cwd.endsWith(p.label.slice(1))) continue;
    const home = p.cwd.slice(0, p.cwd.length - p.label.length + 1);
    if (root.startsWith(home + "/")) return "~" + root.slice(home.length);
  }
  return root;
}

function Empty({ title, text }: { title: string; text: string }) {
  return (
    <div class="empty-state">
      <div>{title}</div>
      <div class="muted small">{text}</div>
    </div>
  );
}
