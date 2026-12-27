// Atlas Library: Instructions preview (with editable source via doc.open, never read-only Markdown)
// and Skills management (create, edit, archive/unarchive bound to version/hash).

import { useEffect, useState } from "preact/hooks";
import type { AtlasView, DocId, FileArg, InstructionFile, InstructionRow, InstructionWarning, OrAll, ProjectId, SkillRow, ToolScope } from "../../net/protocol.ts";
import { Badge, Button, Card, Chip, Empty, FIELD, Section } from "../../ui/kit.tsx";
import { useHost, usePage, useShown, useViews } from "../app/context.ts";
import { projects } from "../store/select.ts";
import { useMayEver } from "../use.ts";
import { words } from "../words.ts";
import { May, nameOf, Press, Read } from "./look.tsx";
import { useUnsent } from "./unsent.ts";

const WARNINGS: { readonly [W in InstructionWarning]: string } = {
  cut_off: "Cut off",
  too_long: "Too long",
  said_twice: "Said twice",
};

const SKILL_NAME = /^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$/;

export function Instructions({ atlas }: { atlas: AtlasView | undefined }) {
  const page = usePage();
  const host = useHost();
  const files = useViews((views) => views.tools?.instruction_files ?? []);
  const activeProject = useViews((views) => {
    const id = views.tools?.place && "project" in views.tools.place ? views.tools.place.project : views.desk?.project;
    return id ? views.projects?.[id] : undefined;
  });
  const fileTreeRoot = useViews((views) => views.file_tree?.root);
  const mayOpenDoc = useMayEver(page.core, "doc.open");
  const [editing, setEditing] = useState<InstructionFile | null>(null);
  const epoch = useShown((it) => it.welcome?.store_epoch);

  useEffect(() => setEditing(null), [epoch]);

  const wrongCheckout = Boolean(activeProject && fileTreeRoot && fileTreeRoot !== activeProject.folder);

  return (
    <div class="flex flex-col gap-5">
      {files.length ? (
        <Section title="Project instruction files">
          {wrongCheckout ? <Empty>Switch Files to the project checkout first to edit project instructions here.</Empty> : null}
          <div class="flex flex-col gap-2 px-1">
            {files.map((file) => (
              <Card key={file.name}>
                <div class="flex flex-wrap items-center gap-2">
                  <div class="min-w-0 flex-1">
                    <p class="truncate text-md font-semibold">{file.name}</p>
                    <p class="break-words text-sm text-muted">{file.why_not ?? (file.there ? "Present in this project" : "Not created yet")}</p>
                  </div>
                  <Badge tone={file.there ? "success" : "plain"}>{file.there ? "Present" : "Missing"}</Badge>
                  {!wrongCheckout && !file.why_not && file.path && mayOpenDoc ? (
                    <Button intent="primary" onClick={() => setEditing(file)}>
                      {file.there ? "Edit here" : "Create & edit"}
                    </Button>
                  ) : null}
                </div>
              </Card>
            ))}
          </div>
          {editing && editing.path ? <InstructionEditor key={editing.path} file={editing} path={editing.path} onClose={() => setEditing(null)} /> : null}
        </Section>
      ) : null}

      <May command="library.instructions">
        <Section title="Instruction plan">
          <p class="px-3 text-sm text-muted">Shared instructions and writing them into harnesses stay on {host}.</p>
          <Read command="library.instructions" args={{}} since={atlas?.last_change}>
            {({ files: rows, native }) => (
              <div class="flex flex-col gap-3">
                {rows.length ? rows.map((row, n) => <InstructionCard key={`${row.target.kind}:${"harness" in row.target ? row.target.harness : "all"}:${n}`} row={row} />) : <Empty>No instruction layers found.</Empty>}
                {native.length ? (
                  <Section title="Harness native files" count={native.length}>
                    {native.map((it, n) => (
                      <div key={`${it.harness}:${it.name}:${n}`} class="flex flex-wrap items-center gap-2 border-b border-subtle px-3 py-2">
                        <div class="min-w-0 flex-1">
                          <p class="truncate text-md">{it.name}</p>
                          <p class="truncate text-sm text-muted">{[nameOf(it.harness), it.tokens !== undefined ? `${it.tokens} tokens` : ""].filter(Boolean).join(" · ")}</p>
                        </div>
                        {it.in_deckhand ? <Badge tone="info">In Deckhand</Badge> : null}
                        {it.shadows ? <Badge tone="warning">Shadows</Badge> : null}
                      </div>
                    ))}
                  </Section>
                ) : null}
              </div>
            )}
          </Read>
        </Section>
      </May>
    </div>
  );
}

function InstructionCard({ row }: { row: InstructionRow }) {
  const who = row.target.kind === "everyone" ? "Everyone" : nameOf(row.target.harness);
  return (
    <Card class="mx-1">
      <div class="flex flex-wrap items-center gap-2">
        <p class="min-w-0 flex-1 truncate text-md font-semibold">{who}</p>
        <Badge>{row.mode}</Badge>
        <Badge>{row.tokens} tokens</Badge>
        {row.read_only ? <Badge tone="plain">Read-only</Badge> : null}
        {row.warnings.map((w) => <Badge key={w} tone="warning">{WARNINGS[w]}</Badge>)}
      </div>
      {row.note ? <p class="break-words text-sm text-muted">{row.note}</p> : null}
      {row.text ? <pre class="max-h-60 overflow-auto whitespace-pre-wrap break-words rounded-md bg-subtle p-2 font-mono text-code">{row.text}</pre> : <Empty>Empty.</Empty>}
    </Card>
  );
}

/** Opens the instruction file's editable source via `doc.open` (never read-only Markdown preview). */
function InstructionEditor({ file, path, onClose }: { file: InstructionFile; path: FileArg; onClose: () => void }) {
  const page = usePage();
  const [state, setState] = useState<{ status: "loading" } | { status: "error"; message: string } | { status: "ready"; doc: DocId; rev: number; readonly: boolean; original: string }>({ status: "loading" });
  const [text, setText] = useState("");
  const [saving, setSaving] = useState(false);
  const isDirty = state.status === "ready" && text !== state.original;

  useUnsent(page.core, isDirty, () => {
    setText("");
    onClose();
  });

  useEffect(() => {
    let active = true;
    let openedDoc: DocId | null = null;
    void (async () => {
      const ended = await page.core.run("doc.open", { target: { kind: "path", path }, attach: true, interactive: true });
      if (!active) return;
      if (ended.end !== "ok") {
        setState({ status: "error", message: words(ended) ?? "Could not open file." });
        return;
      }
      openedDoc = ended.reply.doc;
      const payload = await page.core.payload(ended.reply.text);
      if (!active) return;
      if (payload.end !== "whole") {
        setState({ status: "error", message: "The file contents were lost before arriving." });
        return;
      }
      const source = new TextDecoder().decode(payload.bytes);
      setText(source);
      setState({ status: "ready", doc: ended.reply.doc, rev: ended.reply.rev, readonly: ended.reply.readonly, original: source });
    })();
    return () => {
      active = false;
      if (openedDoc && page.core.can("doc.close")) {
        void page.core.run("doc.close", { doc: openedDoc, which: { all: true } }, { link: page.core.shown.getState().link.no });
      }
    };
  }, [page.core, path]);

  const save = async () => {
    if (state.status !== "ready" || state.readonly || !isDirty || saving) return;
    setSaving(true);
    try {
      const edited = await page.run("doc.edit", {
        doc: state.doc,
        base_rev: state.rev,
        changes: [{ at: 0, delete: new TextEncoder().encode(state.original).length, insert: text }],
      });
      if (edited.end !== "ok") return;
      const saved = await page.run("doc.save", { doc: state.doc, rev: edited.reply.rev });
      if (saved.end === "ok") {
        setState({ ...state, rev: edited.reply.rev, original: text });
        page.says(`Saved ${file.name}.`);
      }
    } finally {
      setSaving(false);
    }
  };

  return (
    <Card class="mx-1">
      <div class="flex items-center gap-2">
        <p class="min-w-0 flex-1 truncate text-md font-semibold">Editing {file.name} (source)</p>
        <Button intent="ghost" onClick={onClose}>Close editor</Button>
      </div>
      {state.status === "loading" ? <Empty>Opening source…</Empty> : null}
      {state.status === "error" ? <Empty>{state.message}</Empty> : null}
      {state.status === "ready" ? (
        <>
          <textarea
            class={`${FIELD} font-mono`}
            rows={8}
            aria-label={`Edit ${file.name}`}
            readOnly={state.readonly || saving}
            value={text}
            onInput={(e) => setText(e.currentTarget.value)}
          />
          {state.readonly ? <p class="text-sm text-muted">This file is read-only.</p> : null}
          <div class="flex flex-wrap gap-2">
            {!state.readonly ? (
              <May command="doc.save">
                <Button intent="primary" isBusy={saving} disabled={!isDirty} onClick={() => void save()}>
                  Save source
                </Button>
              </May>
            ) : null}
          </div>
        </>
      ) : null}
    </Card>
  );
}

// ---- skills

export function Skills() {
  const page = usePage();
  const mayWrite = useMayEver(page.core, "skill.write");
  const library = useViews((views) => views.library);
  const allProjects = useViews(projects);
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [body, setBody] = useState("");
  const [scopeProject, setScopeProject] = useState<ProjectId | "all">("all");
  const [busy, setBusy] = useState(false);

  const isDirty = creating && (name.trim().length > 0 || description.trim().length > 0 || body.trim().length > 0);
  useUnsent(page.core, isDirty, () => {
    setCreating(false);
    setName("");
    setDescription("");
    setBody("");
    setScopeProject("all");
  });

  const trimmedName = name.trim();
  const nameValid = SKILL_NAME.test(trimmedName);

  const createSkill = async (event: Event) => {
    event.preventDefault();
    if (!mayWrite || !nameValid || busy) return;
    setBusy(true);
    try {
      const scope: OrAll<ToolScope> = scopeProject === "all" ? { all: true } : { projects: [scopeProject] };
      const ended = await page.run("skill.write", {
        skill: trimmedName,
        op: "add",
        scope,
        ...(description.trim() ? { description: description.trim() } : {}),
        ...(body.trim() ? { body: body.trim() } : {}),
      });
      if (ended.end === "ok") {
        setCreating(false);
        setName("");
        setDescription("");
        setBody("");
        setScopeProject("all");
        page.says(ended.reply.proposal ? "Skill proposed for review." : `Created skill ${ended.reply.skill}.`);
      }
    } finally {
      setBusy(false);
    }
  };

  const rows = library?.skills ?? [];

  return (
    <Section
      title="Skills"
      count={rows.length}
      end={
        <May command="skill.write">
          <Button icon="plus" onClick={() => setCreating((v) => !v)}>
            {creating ? "Cancel skill" : "Create skill"}
          </Button>
        </May>
      }
    >
      {library?.problem ? <Empty>{library.problem}</Empty> : null}
      {library?.refreshing ? <Empty>Refreshing skills…</Empty> : null}
      {creating ? (
        <Card class="mx-1">
          <form class="flex flex-col gap-3" onSubmit={(e) => void createSkill(e)}>
            <input
              class={FIELD}
              type="text"
              aria-label="Skill name"
              placeholder="Skill name (e.g. deploy-check)"
              value={name}
              readOnly={busy}
              onInput={(e) => setName(e.currentTarget.value)}
            />
            <input
              class={FIELD}
              type="text"
              aria-label="Skill description"
              placeholder="Short description"
              value={description}
              readOnly={busy}
              onInput={(e) => setDescription(e.currentTarget.value)}
            />
            <textarea
              class={FIELD}
              rows={4}
              aria-label="Skill instructions"
              placeholder="Skill instructions"
              value={body}
              readOnly={busy}
              onInput={(e) => setBody(e.currentTarget.value)}
            />
            <div class="flex flex-wrap gap-2" role="group" aria-label="Skill scope">
              <Chip on={scopeProject === "all"} onClick={() => setScopeProject("all")}>Everywhere</Chip>
              {allProjects.filter((p) => !p.missing).map((p) => (
                <Chip key={p.project} on={scopeProject === p.project} onClick={() => setScopeProject(p.project)}>{p.name}</Chip>
              ))}
            </div>
            <May command="skill.write">
              <div class="flex flex-wrap gap-2">
                <Button type="submit" intent="primary" isBusy={busy} disabled={!nameValid}>
                  Save new skill
                </Button>
              </div>
            </May>
          </form>
        </Card>
      ) : null}
      {rows.length ? (
        <div class="flex flex-col gap-2 px-1">
          {rows.map((row) => <SkillCard key={`${row.skill}:${row.version}:${row.hash ?? ""}:${row.status}`} row={row} />)}
        </div>
      ) : (
        <Empty>{library ? "No skills listed yet." : "Skills aren't known yet."}</Empty>
      )}
    </Section>
  );
}

function SkillCard({ row }: { row: SkillRow }) {
  const page = usePage();
  const [editing, setEditing] = useState(false);
  const [description, setDescription] = useState(row.description);
  const [body, setBody] = useState(row.text ?? "");
  const [busy, setBusy] = useState(false);

  const hasRevision = row.version > 0 || Boolean(row.hash);
  const editable = row.origin !== "deckhand" && !row.locked && hasRevision;
  const revArgs = { ...(row.version > 0 ? { version: row.version } : {}), ...(row.hash ? { hash: row.hash } : {}) };
  const isDirty = editing && (description !== row.description || body !== (row.text ?? ""));

  useUnsent(page.core, isDirty, () => {
    setEditing(false);
    setDescription(row.description);
    setBody(row.text ?? "");
  });

  const saveEdit = async (event: Event) => {
    event.preventDefault();
    if (!editable || busy) return;
    setBusy(true);
    try {
      const ended = await page.run("skill.write", {
        skill: row.skill,
        op: "update",
        description: description.trim(),
        body,
        ...revArgs,
      });
      if (ended.end === "ok") {
        setEditing(false);
        page.says(ended.reply.proposal ? "Skill update proposed for review." : `Updated ${row.skill}.`);
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card>
      <div class="flex flex-wrap items-center gap-2">
        <div class="min-w-0 flex-1">
          <p class="truncate text-md font-semibold">{row.skill}</p>
          {row.description ? <p class="break-words text-sm text-secondary">{row.description}</p> : null}
          <p class="text-sm text-muted">{[`v${row.version}`, row.origin, `${row.uses} uses`].join(" · ")}</p>
        </div>
        <Badge tone={row.status === "active" ? "success" : row.status === "archived" ? "plain" : "warning"}>{row.status}</Badge>
        {row.locked ? <Badge tone="warning">Locked</Badge> : null}
      </div>
      {editable ? (
        <May command="skill.write">
          <div class="flex flex-wrap gap-2">
            {row.status !== "archived" ? (
              <>
                <Button label={`Edit ${row.skill}`} onClick={() => setEditing((v) => !v)}>
                  {editing ? "Cancel edit" : "Edit"}
                </Button>
                <Press
                  key={`archive:${row.skill}:${row.version}:${row.hash ?? ""}`}
                  command="skill.write"
                  label={`Archive ${row.skill}`}
                  does={() => page.run("skill.write", { skill: row.skill, op: "archive", ...revArgs })}
                >
                  Archive
                </Press>
              </>
            ) : (
              <Press
                key={`unarchive:${row.skill}:${row.version}:${row.hash ?? ""}`}
                command="skill.write"
                label={`Unarchive ${row.skill}`}
                does={() => page.run("skill.write", { skill: row.skill, op: "unarchive", ...revArgs })}
              >
                Unarchive
              </Press>
            )}
          </div>
          {editing ? (
            <form class="flex flex-col gap-2" onSubmit={(e) => void saveEdit(e)}>
              <input
                class={FIELD}
                type="text"
                aria-label={`Description for ${row.skill}`}
                value={description}
                readOnly={busy}
                onInput={(e) => setDescription(e.currentTarget.value)}
              />
              <textarea
                class={FIELD}
                rows={4}
                aria-label={`Instructions for ${row.skill}`}
                value={body}
                readOnly={busy}
                onInput={(e) => setBody(e.currentTarget.value)}
              />
              <div class="flex flex-wrap gap-2">
                <Button type="submit" intent="primary" isBusy={busy}>
                  Save skill changes
                </Button>
              </div>
            </form>
          ) : null}
        </May>
      ) : null}
    </Card>
  );
}
