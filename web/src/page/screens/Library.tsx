// Atlas Library: Instructions preview (with editable source via doc.open, never read-only Markdown)
// and Skills management (create, edit, archive/unarchive bound to version/hash).

import { useEffect, useRef, useState } from "preact/hooks";
import type { AtlasView, InstructionFile, InstructionRow, InstructionWarning, OrAll, ProjectId, SkillRow, ToolScope } from "../../net/protocol.ts";
import { Badge, Button, Card, Chip, Empty, FIELD, Section } from "../../ui/kit.tsx";
import { useHost, usePage, useShown, useViews } from "../app/context.ts";
import { FileToEdit } from "../doc/Document.tsx";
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
  const mayCreateFile = useMayEver(page.core, "file.create");
  const [editing, setEditing] = useState<InstructionFile | null>(null);
  const createSeqRef = useRef(0);
  const epoch = useShown((it) => it.welcome?.store_epoch);
  const projectFolder = activeProject?.folder;

  const wrongCheckout = Boolean(projectFolder && fileTreeRoot && fileTreeRoot !== projectFolder);

  const chooseEditing = (next: InstructionFile | null) => {
    createSeqRef.current++;
    setEditing(next);
  };

  // Invalidate and close any open instruction editor whenever the store or active checkout changes.
  useEffect(() => chooseEditing(null), [epoch, projectFolder, fileTreeRoot, wrongCheckout]);

  const createAndEdit = async (file: InstructionFile) => {
    if (!file.path || wrongCheckout) return;
    const seq = ++createSeqRef.current;
    const still = page.stillHere();
    const expectedFolder = projectFolder;
    const ended = await page.run("file.create", { path: file.path });
    if (ended.end !== "ok" || !still() || createSeqRef.current !== seq) return;
    const views = page.core.shown.getState().views;
    const nowRoot = views.file_tree?.root;
    if (expectedFolder && nowRoot && nowRoot !== expectedFolder) return;
    setEditing({ ...file, there: true, path: ended.reply.path });
  };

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
                    file.there ? (
                      <Button intent="primary" onClick={() => chooseEditing(file)}>
                        Edit here
                      </Button>
                    ) : mayCreateFile ? (
                      <Press key={`create:${file.path}`} command="file.create" intent="primary" does={() => createAndEdit(file)}>
                        Create & edit
                      </Press>
                    ) : null
                  ) : null}
                </div>
              </Card>
            ))}
          </div>
          {!wrongCheckout && editing && editing.path ? (
            <Card class="mx-1">
              <div class="flex items-center gap-2">
                <p class="min-w-0 flex-1 truncate text-md font-semibold">Editing {editing.name} (source)</p>
                <Button intent="ghost" onClick={() => chooseEditing(null)}>Close editor</Button>
              </div>
              <FileToEdit key={editing.path} core={page.core} path={editing.path} onLostProblem={(msg) => page.says(msg, true)} />
            </Card>
          ) : null}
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
  const mayList = useMayEver(page.core, "skill.list");
  const [editing, setEditing] = useState(false);
  const [loaded, setLoaded] = useState<
    | { status: "idle" }
    | { status: "loading" }
    | { status: "error"; message: string }
    | { status: "ready"; row: SkillRow & { readonly text: string } }
  >({ status: "idle" });
  const [description, setDescription] = useState(row.description);
  const [body, setBody] = useState("");
  const [busy, setBusy] = useState(false);
  const loadSeq = useRef(0);

  const hasRevision = row.version > 0 || Boolean(row.hash);
  const editable = row.origin !== "deckhand" && !row.locked && hasRevision;
  const revArgs = { ...(row.version > 0 ? { version: row.version } : {}), ...(row.hash ? { hash: row.hash } : {}) };
  const isDirty = editing && loaded.status === "ready" && (description !== loaded.row.description || body !== loaded.row.text);

  useEffect(() => () => { loadSeq.current++; }, []);

  useUnsent(page.core, isDirty, () => {
    loadSeq.current++;
    setEditing(false);
    setLoaded({ status: "idle" });
    setDescription(row.description);
    setBody("");
  });

  const toggleEdit = async () => {
    if (editing) {
      loadSeq.current++;
      setEditing(false);
      setLoaded({ status: "idle" });
      setDescription(row.description);
      setBody("");
      return;
    }
    setEditing(true);
    setLoaded({ status: "loading" });
    const seq = ++loadSeq.current;
    const ended = await page.core.run("skill.list", { edit: row.skill });
    if (seq !== loadSeq.current) return;
    if (ended.end !== "ok") {
      setLoaded({ status: "error", message: words(ended) ?? "Could not load skill instructions." });
      return;
    }
    const found = ended.reply.skills.find((it) => it.skill === row.skill && it.text !== undefined);
    if (!found || found.text === undefined) {
      setLoaded({ status: "error", message: "Skill text could not be read." });
      return;
    }
    setDescription(found.description);
    setBody(found.text);
    setLoaded({ status: "ready", row: found as SkillRow & { readonly text: string } });
  };

  const saveEdit = async (event: Event) => {
    event.preventDefault();
    if (!editable || busy || loaded.status !== "ready") return;
    const trimmedDesc = description.trim();
    const descChanged = trimmedDesc !== loaded.row.description;
    const bodyChanged = body !== loaded.row.text;
    if (!descChanged && !bodyChanged) return;
    setBusy(true);
    try {
      const ended = await page.run("skill.write", {
        skill: row.skill,
        op: "update",
        ...(descChanged ? { description: trimmedDesc } : {}),
        ...(bodyChanged ? { body } : {}),
        ...(loaded.row.version > 0 ? { version: loaded.row.version } : {}),
        ...(loaded.row.hash ? { hash: loaded.row.hash } : {}),
      });
      if (ended.end === "ok") {
        setEditing(false);
        setLoaded({ status: "idle" });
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
                {mayList ? (
                  <Button label={`Edit ${row.skill}`} onClick={() => void toggleEdit()}>
                    {editing ? "Cancel edit" : "Edit"}
                  </Button>
                ) : null}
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
            loaded.status === "loading" ? (
              <Empty>Loading skill…</Empty>
            ) : loaded.status === "error" ? (
              <Empty>{loaded.message}</Empty>
            ) : loaded.status === "ready" ? (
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
                  <Button type="submit" intent="primary" isBusy={busy} disabled={!isDirty}>
                    Save skill changes
                  </Button>
                </div>
              </form>
            ) : null
          ) : null}
        </May>
      ) : null}
    </Card>
  );
}
