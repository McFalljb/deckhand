// A Changes tab: its checkout's changed files (the files selector's changes) and the diff of the
// one tapped. The core sends a diff's text only for the file its own view has selected
// (files.changes.files[].diff). changes_select asks for one: a core whose hello does not offer it
// yet still sends a file git does not have (drawn whole, as added) and opens any file that is there.

import { useEffect, useState } from "preact/hooks";
import { useClient } from "../app/ctx.ts";
import { useApp } from "../store/hooks.ts";
import type { ChangeRow } from "../store/types.ts";
import { Badge, Button, cx, Empty, Row, Section, type Tone } from "../ui/kit.tsx";
import { DiffView } from "./Diff.tsx";
import { useDoc } from "./Doc.tsx";

const STATUS: Record<string, [string, Tone]> = {
  M: ["Modified", "info"],
  A: ["Added", "success"],
  D: ["Deleted", "danger"],
  R: ["Renamed", "info"],
  U: ["Conflict", "warning"],
  untracked: ["New", "success"],
};
const keyOf = (f: ChangeRow) => `${f.scope}:${f.status}:${f.path}`;
const count = (n: number, sign: string) => (n > 0 ? `${sign}${n}` : "");

export function Changes({ tab }: { tab: number }) {
  const client = useClient();
  const changes = useApp((s) => s.files.changes);
  const compact = useApp((s) => s.ui.profile === "compact");
  const [open, setOpen] = useState("");
  const [root, setRoot] = useState("");
  // the checkout's folder: the view names its files relative to it
  useEffect(() => {
    let live = true;
    void client.run({ type: "changes_list", tab_id: tab }, { quiet: true }).then((r) => live && setRoot(String(r.data?.root ?? "")));
    return () => {
      live = false;
    };
  }, [tab]);
  if (!changes || changes.selected !== tab) return <Empty>Reading the changes…</Empty>;
  const files = changes.files ?? [];
  const at = files.find((f) => keyOf(f) === open);
  const select = (f: ChangeRow) => {
    setOpen(keyOf(f));
    if (client.can("changes_select")) void client.run({ type: "changes_select", tab_id: tab, path: f.path, status: f.status, scope: f.scope }, { key: "changes_select" });
  };
  const list = (scope: string, title: string) => {
    const rows = files.filter((f) => f.scope === scope);
    if (!rows.length) return null;
    return (
      <Section title={title} count={rows.length}>
        {rows.map((f) => {
          const [word, tone] = STATUS[f.status] ?? [f.status, "plain"];
          return (
            <Row
              key={keyOf(f)}
              on={keyOf(f) === open}
              title={f.path}
              sub={[f.staged ? "Staged" : "", count(f.additions, "+"), count(f.deletions, "−")].filter(Boolean).join("  ")}
              end={<Badge tone={tone}>{word}</Badge>}
              onClick={() => select(f)}
            />
          );
        })}
      </Section>
    );
  };
  const shown = at ? <Change key={keyOf(at)} f={at} path={root ? `${root}/${at.path}` : ""} onBack={() => setOpen("")} /> : null;
  if (compact && shown) return shown;
  return (
    <div class="flex min-h-0 flex-1">
      <div class={cx("flex min-h-0 flex-col gap-4 overflow-y-auto p-2", shown ? "w-80 shrink-0 border-r border-subtle" : "flex-1")}>
        {changes.branch ? <p class="truncate px-3 text-sm text-muted">On {changes.branch}</p> : null}
        {changes.error ? <Empty>{changes.error}</Empty> : null}
        {list("uncommitted", "Not committed")}
        {list("committed", "Committed on this branch")}
        {files.length || changes.error ? null : <Empty>{changes.loading ? "Reading the changes…" : "No changes."}</Empty>}
      </div>
      {shown}
    </div>
  );
}

function Change({ f, path, onBack }: { f: ChangeRow; path: string; onBack: () => void }) {
  const client = useClient();
  const gone = f.status === "D";
  // only where the file on disk is all there is: a staged or committed one may have changed since
  const untracked = !!f.untracked && !f.staged && f.scope === "uncommitted";
  return (
    <div class="flex min-h-0 min-w-0 flex-1 flex-col">
      <div class="flex items-center gap-1 border-b border-subtle p-1">
        <Button intent="ghost" icon="back" label="Back to the list" onClick={onBack} />
        <span class="min-w-0 flex-1 truncate text-md font-semibold">{f.path}</span>
        {gone || !path ? null : <Button busy={`show:${path}`} onClick={() => void client.open({ type: "show_file", path }, `show:${path}`)}>Open file</Button>}
      </div>
      <div class="min-h-0 flex-1 overflow-y-auto p-2">
        {f.binary ? <Empty>A binary file: there is no text to compare.</Empty>
          : f.selected && f.diff_loading ? <Empty>Reading the diff…</Empty>
          : f.selected && f.diff !== undefined ? <>{f.diff_notice ? <Empty>{f.diff_notice}</Empty> : null}<DiffView text={f.diff} /></>
          : untracked && path ? <Added path={path} name={f.path} />
          : <Empty>{gone ? "This file was deleted. Its old text shows in Deckhand's own window." : "This Deckhand does not send this file's diff to a browser yet. Open the file to read it as it is now."}</Empty>}
      </div>
    </div>
  );
}

// A file git did not have: every line is new.
function Added({ path, name }: { path: string; name: string }) {
  const doc = useDoc({ path });
  if (doc.error) return <Empty>{doc.error}</Empty>;
  if (doc.loading) return <Empty>Opening…</Empty>;
  const text = doc.view.endsWith("\n") ? doc.view.slice(0, -1) : doc.view;
  return <DiffView files={[{ path: name, lines: text ? text.split("\n").map((t, i) => ({ op: "+" as const, text: t, a: 0, b: i + 1 })) : [] }]} />;
}
