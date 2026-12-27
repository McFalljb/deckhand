// File actions (create, rename, cut/copy/paste, duplicate, Trash, Undo Trash, local path copy)
// and recoverable unsaved documents (`views.recoverable` + `doc.recover`).

import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { createStore, type StoreApi } from "zustand/vanilla";
import type { Core } from "../../net/core.ts";
import { textOf } from "../../net/frames.ts";
import type { FileArg, FileRow, FileRows, RecoverableRow, SessionId, TrashId, TrashedFile } from "../../net/protocol.ts";
import { Badge, Button, Card, FIELD, Section } from "../../ui/kit.tsx";
import { usePage, useViews } from "../app/context.ts";
import { TwoTexts } from "../doc/Disk.tsx";
import { taken } from "../doc/text.ts";
import { keyOf } from "../store/page.ts";
import { useMayEver, useStore } from "../use.ts";
import { named, words } from "../words.ts";
import { ago, Press } from "./look.tsx";

export interface FileClipboard {
  readonly id: number;
  readonly mode: "cut" | "copy";
  readonly root: FileArg;
  readonly paths: readonly FileArg[];
}
export interface TrashBatch {
  readonly id: number;
  readonly root: FileArg;
  readonly items: readonly (TrashedFile & { readonly trash: TrashId })[];
}
export interface FileWorkState {
  readonly gen: number;
  readonly nextId: number;
  readonly clipboard: FileClipboard | null;
  readonly lastTrashed: TrashBatch | null;
}
const INITIAL_WORK: FileWorkState = { gen: 0, nextId: 1, clipboard: null, lastTrashed: null };
const workStores = new WeakMap<Core, StoreApi<FileWorkState>>();

/** Per-core file clipboard and last trashed batch; resets on pairing end or store epoch change. */
export function fileWorkOf(core: Core): StoreApi<FileWorkState> {
  let store = workStores.get(core);
  if (store) return store;
  store = createStore<FileWorkState>(() => INITIAL_WORK);
  core.shown.subscribe(({ welcome, link }, before) => {
    const pairingEnded = (!welcome && before.welcome) || (link.is === "unpaired" && before.link.is !== "unpaired");
    const storeChanged = welcome && before.welcome && welcome.store_epoch !== before.welcome.store_epoch;
    if (pairingEnded || storeChanged) {
      store!.setState((s) => ({ gen: s.gen + 1, nextId: s.nextId, clipboard: null, lastTrashed: null }), true);
    }
  });
  workStores.set(core, store);
  return store;
}

export const joinPath = (dir: FileArg, name: string): FileArg => `${dir.replace(/\/+$/, "")}/${name.replace(/^\/+/, "")}`;
export const baseOf = (path: FileArg): string => path.split("/").filter(Boolean).at(-1) ?? path;
export const parentOf = (path: FileArg, root: FileArg): FileArg => {
  if (path === root) return root;
  const cut = path.lastIndexOf("/");
  return cut > root.length ? path.slice(0, cut) : root;
};
export const relOf = (root: FileArg, path: FileArg): string => {
  if (path === root) return ".";
  const prefix = `${root.replace(/\/+$/, "")}/`;
  if (path.startsWith(prefix)) return path.slice(prefix.length);
  const stripped = named(path).replace(/^@[0-9a-f]{32}$/, "");
  return stripped || ".";
};
export const isSafeName = (name: string): boolean => {
  const t = name.trim();
  return t.length > 0 && t !== "." && t !== ".." && !/[\\/\0]/.test(t);
};

/** Only a complete, single-page, error-free tree with addressable rows may offer Select all. */
export const isCompleteTree = (tree: FileRows): boolean =>
  !tree.loading && tree.pages <= 1 && !tree.more && !tree.problem && tree.rows.length > 0 && tree.rows.every((r) => r.path !== undefined && !r.more && !r.problem);

/** Intersects user-chosen paths with what is actually shown, preserving exact user choice. */
export function visibleSelection(chosen: readonly FileArg[], rows: readonly FileRow[]): FileArg[] {
  const shownPaths = new Set(rows.flatMap((r) => (r.path ? [r.path] : [])));
  return chosen.filter((p) => shownPaths.has(p));
}

type PromptMode = { readonly kind: "new-file" | "new-folder"; readonly dir: FileArg } | { readonly kind: "rename"; readonly from: FileArg; readonly dir: FileArg };

export function FileActionBar(props: {
  readonly root: FileArg;
  readonly tree: FileRows;
  readonly session?: SessionId;
  readonly selected: readonly FileArg[];
  readonly onSelect: (paths: readonly FileArg[]) => void;
}) {
  const page = usePage(), { core } = page, work = fileWorkOf(core);
  const { clipboard, lastTrashed } = useStore(work, (s) => s);
  const [prompt, setPrompt] = useState<PromptMode | null>(null);
  const [nameInput, setNameInput] = useState("");
  const rootRef = useRef(props.root);
  const deadRef = useRef(false);
  rootRef.current = props.root;
  useEffect(() => {
    setPrompt(null);
    setNameInput("");
  }, [props.root]);
  useEffect(() => () => void (deadRef.current = true), []);

  const mayCreate = useMayEver(core, "file.create");
  const mayMkdir = useMayEver(core, "file.create_folder");
  const mayMove = useMayEver(core, "file.move");
  const mayCopy = useMayEver(core, "file.copy");
  const mayTrash = useMayEver(core, "file.trash");
  const mayRestore = useMayEver(core, "file.restore");

  const chosen = useMemo(() => visibleSelection(props.selected, props.tree.rows), [props.selected, props.tree.rows]);
  const complete = isCompleteTree(props.tree);
  const rowsByPath = useMemo(() => new Map(props.tree.rows.flatMap((r) => (r.path ? [[r.path, r] as const] : []))), [props.tree.rows]);
  const firstSelected = chosen.length === 1 ? rowsByPath.get(chosen[0]) : undefined;
  const targetDir = firstSelected?.kind === "folder" && firstSelected.path ? firstSelected.path : firstSelected?.path ? parentOf(firstSelected.path, props.root) : props.root;

  const openPrompt = (mode: PromptMode, initial = "") => (setPrompt(mode), setNameInput(initial));
  const submitPrompt = async () => {
    if (!prompt) return;
    const submittedRoot = props.root;
    const submittedPrompt = prompt;
    const { gen } = work.getState();
    const trimmed = nameInput.trim();
    if (!isSafeName(trimmed)) return page.says("Enter a valid file or folder name without slashes.", true);
    const target = joinPath(submittedPrompt.dir, trimmed);
    if (submittedPrompt.kind === "new-file") {
      const ended = await page.run("file.create", { path: target });
      if (ended.end === "ok" && !deadRef.current && rootRef.current === submittedRoot && work.getState().gen === gen) {
        setPrompt(null);
        setNameInput("");
        if (core.can("file.open")) void page.run("file.open", { path: ended.reply.path, ...(props.session ? { session: props.session } : {}) });
      }
    } else if (submittedPrompt.kind === "new-folder") {
      const ended = await page.run("file.create_folder", { path: target });
      if (ended.end === "ok" && !deadRef.current && rootRef.current === submittedRoot && work.getState().gen === gen) {
        setPrompt(null);
        setNameInput("");
      }
    } else if (submittedPrompt.kind === "rename") {
      const ended = await page.run("file.move", { from: submittedPrompt.from, to: target });
      if (ended.end === "ok" && !deadRef.current && rootRef.current === submittedRoot && work.getState().gen === gen) {
        setPrompt(null);
        setNameInput("");
        props.onSelect([]);
      }
    }
  };

  const doPaste = async () => {
    if (!clipboard || !clipboard.paths.length) return;
    if (clipboard.root !== props.root) {
      page.says(clipboard.mode === "cut" ? "Cut and paste stay within one checkout. Switch back to that checkout to paste." : "Copying across checkouts stays at your Mac.", true);
      return;
    }
    const { gen } = work.getState();
    const activeClip = clipboard;
    const pasteRoot = props.root;
    const pasteDir = targetDir;
    const failed: string[] = [];
    const remaining: FileArg[] = [];
    let okCount = 0;
    for (const src of activeClip.paths) {
      if (work.getState().gen !== gen) return;
      const dest = joinPath(pasteDir, baseOf(src));
      if (activeClip.mode === "cut") {
        const ended = await page.run("file.move", { from: src, to: dest });
        if (work.getState().gen !== gen) return;
        if (ended.end === "ok") okCount++;
        else (failed.push(`${relOf(pasteRoot, src)}: ${words(ended) ?? "failed"}`), remaining.push(src));
      } else {
        const ended = await page.run("file.copy", { from: src, to: dest });
        if (work.getState().gen !== gen) return;
        if (ended.end === "ok") {
          okCount += ended.reply.copied;
          for (const p of [...ended.reply.failed, ...ended.reply.skipped]) failed.push(`${relOf(pasteRoot, p.path)}: ${p.why}`);
        } else {
          failed.push(`${relOf(pasteRoot, src)}: ${words(ended) ?? "failed"}`);
        }
      }
    }
    if (work.getState().gen !== gen) return;
    if (activeClip.mode === "cut") {
      work.setState((s) => {
        if (s.gen !== gen || s.clipboard?.id !== activeClip.id) return s;
        return {
          ...s,
          nextId: s.nextId + 1,
          clipboard: remaining.length ? { ...activeClip, id: s.nextId, paths: remaining } : null,
        };
      });
    }
    if (failed.length && okCount > 0) page.says(`Pasted ${okCount}, couldn't paste: ${failed.join("; ")}`, true);
    else if (failed.length) page.says(`Couldn't paste: ${failed.join("; ")}`, true);
    else if (okCount > 0) page.says(`${activeClip.mode === "cut" ? "Moved" : "Copied"} ${okCount} ${okCount === 1 ? "item" : "items"}.`);
  };

  const doDuplicate = async () => {
    if (!chosen.length) return;
    const { gen } = work.getState();
    const dupRoot = props.root;
    const failed: string[] = [];
    let okCount = 0;
    for (const src of chosen) {
      if (work.getState().gen !== gen) return;
      const ended = await page.run("file.copy", { from: src, to: src, unique: true });
      if (work.getState().gen !== gen) return;
      if (ended.end === "ok") {
        okCount += ended.reply.copied;
        for (const p of [...ended.reply.failed, ...ended.reply.skipped]) failed.push(`${relOf(dupRoot, p.path)}: ${p.why}`);
      } else {
        failed.push(`${relOf(dupRoot, src)}: ${words(ended) ?? "failed"}`);
      }
    }
    if (work.getState().gen !== gen) return;
    if (failed.length && okCount > 0) page.says(`Duplicated ${okCount}, couldn't duplicate: ${failed.join("; ")}`, true);
    else if (failed.length) page.says(`Couldn't duplicate: ${failed.join("; ")}`, true);
    else if (okCount > 0) page.says(`Duplicated ${okCount} ${okCount === 1 ? "item" : "items"}.`);
  };

  const doTrash = async () => {
    if (!chosen.length) return;
    const { gen } = work.getState();
    const trashRoot = props.root;
    const paths = [...chosen];
    const ended = await page.run("file.trash", { paths });
    if (work.getState().gen !== gen || ended.end !== "ok") return;
    const { trashed, failed } = ended.reply;
    const restorable = trashed.filter((it): it is TrashedFile & { readonly trash: TrashId } => it.trash !== undefined);
    if (trashed.length) {
      if (restorable.length) {
        work.setState((s) => (s.gen !== gen ? s : { ...s, nextId: s.nextId + 1, lastTrashed: { id: s.nextId, root: trashRoot, items: restorable } }));
      }
      if (!deadRef.current && rootRef.current === trashRoot) {
        const gone = new Set(trashed.map((it) => it.path));
        props.onSelect(paths.filter((p) => !gone.has(p)));
      }
    }
    if (failed.length && trashed.length) page.says(`Trashed ${trashed.length}, couldn't trash: ${failed.map((f) => `${relOf(trashRoot, f.path)} (${f.why})`).join(", ")}`, true);
    else if (failed.length) page.says(`Couldn't trash: ${failed.map((f) => `${relOf(trashRoot, f.path)} (${f.why})`).join(", ")}`, true);
    else if (trashed.length) page.says(`Trashed ${trashed.length} ${trashed.length === 1 ? "item" : "items"}.`);
  };

  const doUndoTrash = async () => {
    if (!lastTrashed?.items.length) return;
    const { gen } = work.getState();
    const activeBatch = lastTrashed;
    const items = [...activeBatch.items];
    const failed: { readonly item: TrashedFile & { readonly trash: TrashId }; readonly why: string }[] = [];
    let okCount = 0;
    for (const item of items) {
      if (work.getState().gen !== gen) return;
      const ended = await page.run("file.restore", { trash: item.trash });
      if (work.getState().gen !== gen) return;
      if (ended.end === "ok") okCount++;
      else failed.push({ item, why: words(ended) ?? "couldn't restore" });
    }
    if (work.getState().gen !== gen) return;
    work.setState((s) => {
      if (s.gen !== gen || s.lastTrashed?.id !== activeBatch.id) return s;
      return {
        ...s,
        nextId: s.nextId + 1,
        lastTrashed: failed.length ? { id: s.nextId, root: activeBatch.root, items: failed.map((f) => f.item) } : null,
      };
    });
    if (failed.length && okCount > 0) page.says(`Restored ${okCount}, couldn't restore: ${failed.map((f) => `${relOf(activeBatch.root, f.item.path)} (${f.why})`).join(", ")}`, true);
    else if (failed.length) page.says(`Couldn't restore: ${failed.map((f) => `${relOf(activeBatch.root, f.item.path)} (${f.why})`).join(", ")}`, true);
    else if (okCount > 0) page.says(`Restored ${okCount} ${okCount === 1 ? "item" : "items"}.`);
  };

  const copyRelativePaths = () => {
    if (!chosen.length) return;
    const text = chosen.map((p) => relOf(props.root, p)).join("\n");
    page.asks({ is: "copy", text });
  };

  const canPaste = clipboard !== null && (clipboard.mode === "cut" ? mayMove : mayCopy);
  const selectAllPaths = complete ? props.tree.rows.flatMap((r) => (r.path ? [r.path] : [])) : [];

  return (
    <div class="flex flex-col gap-2 px-1">
      <div class="flex flex-wrap items-center gap-1" role="toolbar" aria-label="File actions">
        {mayCreate ? <Button key={keyOf(["run", "file.create", { path: targetDir }])} icon="plus" onClick={() => openPrompt({ kind: "new-file", dir: targetDir })}>New file</Button> : null}
        {mayMkdir ? <Button key={keyOf(["run", "file.create_folder", { path: targetDir }])} icon="folder" onClick={() => openPrompt({ kind: "new-folder", dir: targetDir })}>New folder</Button> : null}
        {complete ? <Button key={JSON.stringify(["select-all", props.root, selectAllPaths])} onClick={() => props.onSelect(selectAllPaths)}>Select all</Button> : null}
        {chosen.length ? <Button key={JSON.stringify(["clear-sel", chosen])} onClick={() => props.onSelect([])}>Clear ({chosen.length})</Button> : null}
        {canPaste ? <Press key={JSON.stringify(["paste", clipboard.id, clipboard.mode, clipboard.root, targetDir, clipboard.paths])} command={clipboard.mode === "cut" ? "file.move" : "file.copy"} does={doPaste}>Paste ({clipboard.paths.length})</Press> : null}
        {lastTrashed?.items.length && mayRestore ? (
          <Press key={JSON.stringify(["undo-trash", lastTrashed.id, lastTrashed.items.map((it) => it.trash)])} command="file.restore" does={doUndoTrash}>Undo Trash ({lastTrashed.items.length})</Press>
        ) : null}
      </div>

      {chosen.length ? (
        <div class="flex flex-wrap items-center gap-1" role="group" aria-label="Selected file actions">
          {chosen.length === 1 && mayMove ? (
            <Button key={keyOf(["run", "file.move", { from: chosen[0], to: chosen[0] }])} onClick={() => openPrompt({ kind: "rename", from: chosen[0], dir: parentOf(chosen[0], props.root) }, baseOf(chosen[0]))}>Rename</Button>
          ) : null}
          {mayMove ? <Button key={JSON.stringify(["cut", props.root, chosen])} onClick={() => (work.setState((s) => ({ ...s, nextId: s.nextId + 1, clipboard: { id: s.nextId, mode: "cut", root: props.root, paths: [...chosen] } })), page.says(`Cut ${chosen.length} ${chosen.length === 1 ? "item" : "items"}.`))}>Cut</Button> : null}
          {mayCopy ? <Button key={JSON.stringify(["copy", props.root, chosen])} onClick={() => (work.setState((s) => ({ ...s, nextId: s.nextId + 1, clipboard: { id: s.nextId, mode: "copy", root: props.root, paths: [...chosen] } })), page.says(`Copied ${chosen.length} ${chosen.length === 1 ? "item" : "items"}.`))}>Copy</Button> : null}
          {mayCopy ? <Press key={keyOf(["run", "file.copy", { from: chosen[0], to: chosen[0], unique: true }]) + JSON.stringify(chosen)} command="file.copy" does={doDuplicate}>Duplicate</Press> : null}
          <Button key={JSON.stringify(["copy-rel", props.root, chosen])} onClick={copyRelativePaths}>Copy relative path</Button>
          {mayTrash ? <Press key={keyOf(["run", "file.trash", { paths: chosen }])} command="file.trash" intent="danger" does={doTrash}>Trash</Press> : null}
        </div>
      ) : null}

      {prompt ? (
        <form class="flex flex-wrap items-center gap-2 rounded-md border border-default bg-panel p-2" onSubmit={(e) => (e.preventDefault(), void submitPrompt())}>
          <input
            class={FIELD}
            aria-label={prompt.kind === "new-file" ? "New file name" : prompt.kind === "new-folder" ? "New folder name" : "New name"}
            placeholder={prompt.kind === "new-file" ? "File name…" : prompt.kind === "new-folder" ? "Folder name…" : "New name…"}
            value={nameInput}
            onInput={(e) => setNameInput(e.currentTarget.value)}
          />
          <Press
            key={JSON.stringify([prompt, nameInput])}
            intent="primary"
            command={prompt.kind === "new-file" ? "file.create" : prompt.kind === "new-folder" ? "file.create_folder" : "file.move"}
            does={submitPrompt}
          >
            {prompt.kind === "rename" ? "Save name" : prompt.kind === "new-file" ? "Create file" : "Create folder"}
          </Press>
          <Button onClick={() => (setPrompt(null), setNameInput(""))}>Cancel</Button>
        </form>
      ) : null}
    </div>
  );
}

/** Recoverable unsaved documents from `views.recoverable`, for users who may run `doc.recover`. */
export function Recoverable() {
  const page = usePage(), { core } = page;
  const mayRecover = useMayEver(core, "doc.recover");
  const rows = useViews((views) => Object.entries(views.recoverable ?? {}).flatMap(([copy, row]) => (row ? [[copy, row] as const] : [])));
  const [compared, setCompared] = useState<{ readonly copy: string; readonly path: FileArg; readonly rev: number; readonly disk: string; readonly text: string } | null>(null);

  if (!mayRecover || !rows.length) return null;

  const act = async (copy: string, row: RecoverableRow, action: "restore" | "discard" | "compare") => {
    const ended = await page.run("doc.recover", { copy, action });
    if (ended.end !== "ok") return;
    if (action === "restore") {
      setCompared((cur) => (cur?.copy === copy ? null : cur));
      page.says(`Restored ${named(row.path)}.`);
    } else if (action === "discard") {
      setCompared((cur) => (cur?.copy === copy ? null : cur));
      page.says(`Discarded recovery copy of ${named(row.path)}.`);
    } else if (ended.reply.text) {
      const [copyBytes, diskBytes] = await Promise.all([
        core.payload(ended.reply.text),
        ended.reply.disk ? core.payload(ended.reply.disk) : Promise.resolve({ end: "whole" as const, bytes: new Uint8Array() }),
      ]);
      if (copyBytes.end !== "whole" || diskBytes.end !== "whole") return page.says("The recovery comparison didn't arrive.", true);
      setCompared({ copy, path: row.path, rev: row.rev, text: taken(textOf(copyBytes.bytes)), disk: taken(textOf(diskBytes.bytes)) });
    }
  };

  return (
    <Section title="Recoverable unsaved files" count={rows.length}>
      <div class="flex flex-col gap-2 px-1">
        {rows.map(([copy, row]) => (
          <Card key={`${copy} ${row.path} ${row.rev}`}>
            <div class="flex flex-wrap items-center gap-2">
              <span class="min-w-0 flex-1 truncate text-md font-semibold">{named(row.path)}</span>
              {row.diverged ? <Badge tone="warning">Changed on disk</Badge> : null}
              {row.missing ? <Badge tone="danger">File missing</Badge> : null}
              {row.drawn ? <Badge tone="info">Window panel</Badge> : null}
            </div>
            <p class="text-sm text-muted">rev {row.rev} · {row.bytes} B · {ago(row.at)}</p>
            <div class="flex flex-wrap gap-2">
              <Press key={`${keyOf(["run", "doc.recover", { copy, action: "restore" }])} ${row.path} ${row.rev}`} command="doc.recover" intent="primary" does={() => act(copy, row, "restore")}>Restore</Press>
              <Press key={`${keyOf(["run", "doc.recover", { copy, action: "compare" }])} ${row.path} ${row.rev}`} command="doc.recover" does={() => act(copy, row, "compare")}>Compare</Press>
              <Press key={`${keyOf(["run", "doc.recover", { copy, action: "discard" }])} ${row.path} ${row.rev}`} command="doc.recover" intent="danger" does={() => act(copy, row, "discard")}>Discard</Press>
            </div>
            {compared?.copy === copy && compared.rev === row.rev ? (
              <div class="flex flex-col gap-2">
                <div class="flex items-center justify-between gap-2">
                  <span class="text-sm text-secondary">Disk (−) and recovery copy (+)</span>
                  <Button onClick={() => setCompared(null)}>Close compare</Button>
                </div>
                <TwoTexts one={compared.disk} two={compared.text} path={row.path} />
              </div>
            ) : null}
          </Card>
        ))}
      </div>
    </Section>
  );
}
