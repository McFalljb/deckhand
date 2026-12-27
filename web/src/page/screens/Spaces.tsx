// Spaces: the projects of every machine and the chats, Dry Docks, recent folders, conversation search,
// worktrees, session info, and hiding/renaming/forgetting missing projects.

import { useEffect, useRef, useState } from "preact/hooks";
import type { ConversationId, ConversationRow, MachineRow, MachineState, ProjectId, ProjectRow, SessionRow } from "../../net/protocol.ts";
import { Icon } from "../../app/icons.tsx";
import { Badge, Button, Card, Chip, Empty, FIELD, Row, Section, Sheet } from "../../ui/kit.tsx";
import { useHost, usePage, useShown, useSpace, useUi, useViews } from "../app/context.ts";
import { CHATS, earlier, everyProject, isOn, machineName, needing, projects, sessionsIn, spaceName, type Space } from "../store/select.ts";
import { useMayEver } from "../use.ts";
import { words } from "../words.ts";
import { NewButton } from "./NewSession.tsx";
import { SessionInfo } from "./SessionInfo.tsx";
import { Worktrees } from "./Worktrees.tsx";
import { ago, May, nameOf, Press, SessionLine } from "./look.tsx";
import { useUnsent } from "./unsent.ts";

export function Spaces() {
  const space = useSpace();
  return space ? <Looked key={space} space={space} /> : <All />;
}

function All() {
  const page = usePage();
  const isPhone = useUi((it) => it.isPhone);
  const all = useViews(projects);
  const hiddenProjects = useViews((views) => everyProject(views).filter((it) => it.hidden));
  const machines = useViews((views) => views.workspaces?.machines ?? []);
  const docks = useViews((views) => views.workspaces?.docks ?? []);
  const recent = useViews((views) => views.workspaces?.recent ?? []);
  const existingFolders = useViews((views) => new Set(everyProject(views).map((it) => it.folder)));
  const existingDocks = useViews((views) => new Set(everyProject(views).map((it) => it.dock).filter(Boolean)));
  const missingProjects = all.filter((it) => it.missing);
  const mayHide = useMayEver(page.core, "session.hide");
  const [showHidden, setShowHidden] = useState(false);
  const [infoConv, setInfoConv] = useState<ConversationId | null>(null);
  const epoch = useShown((it) => it.welcome?.store_epoch);

  useEffect(() => {
    setShowHidden(false);
    setInfoConv(null);
  }, [epoch]);

  const addableRecent = recent.filter((it) => !it.missing && !existingFolders.has(it.folder));
  const addableDocks = docks.filter((it) => !existingDocks.has(it.dock));

  const addProject = async (what: { kind: "dock"; dock: `dock_${string}` } | { kind: "folder"; folder: string }) => {
    const still = page.stillHere();
    const ended = await page.run("project.add", { what });
    if (ended.end !== "ok" || !still()) return;
    if (page.core.can("project.select")) void page.looksInto(ended.reply.project);
  };

  const markAllRead = async () => {
    const ended = await page.run("session.mark_all_read", {});
    if (ended.end === "ok") page.says(ended.reply.count ? `Marked ${ended.reply.count} as read.` : "Everything is already read.");
  };

  const forgetAllMissing = async () => {
    const ended = await page.run("project.forget_missing", { which: { all: true } });
    if (ended.end === "ok") page.says(ended.reply.count ? `Forgot ${ended.reply.count} missing project(s).` : "No missing projects to forget.");
  };

  const those = (machine: MachineRow | null) => all.filter(isOn(machine)).map((it) => <SpaceRow key={it.project} space={it.project} row={it} />);

  return (
    <div class="flex flex-col gap-5 p-2">
      <Section
        title={useHost()}
        end={
          <div class="flex flex-wrap gap-1">
            {missingProjects.length ? (
              <Press command="project.forget_missing" does={forgetAllMissing}>
                Forget missing
              </Press>
            ) : null}
            <Press command="session.mark_all_read" does={markAllRead}>
              Mark all read
            </Press>
          </div>
        }
      >
        <SpaceRow space={CHATS} />
        {those(null)}
      </Section>

      {machines.map((it) => (
        <Section key={it.machine} title={it.name} end={<Machine row={it} />}>
          {those(it)}
        </Section>
      ))}

      {addableDocks.length ? (
        <Section title="Dry Docks" count={addableDocks.length}>
          {addableDocks.map((dock) => (
            <div key={dock.dock} class="flex flex-wrap items-center gap-2 border-b border-subtle px-3 py-2">
              <div class="min-w-0 flex-1">
                <p class="truncate text-md">{dock.name}</p>
                {dock.resources.length ? (
                  <p class="truncate text-sm text-muted">{dock.resources.map((r) => r.resource.alias).join(" · ")}</p>
                ) : null}
              </div>
              <Press key={`dock:${dock.dock}`} command="project.add" does={() => addProject({ kind: "dock", dock: dock.dock })}>
                Open session
              </Press>
            </div>
          ))}
        </Section>
      ) : null}

      {addableRecent.length ? (
        <Section title="Recent folders" count={addableRecent.length}>
          {addableRecent.map((item) => (
            <div key={item.folder} class="flex flex-wrap items-center gap-2 border-b border-subtle px-3 py-2">
              <p class="min-w-0 flex-1 truncate text-md">{item.name}</p>
              <Press key={`recent:${item.folder}`} command="project.add" does={() => addProject({ kind: "folder", folder: item.folder })}>
                Add project
              </Press>
            </div>
          ))}
        </Section>
      ) : null}

      {hiddenProjects.length && mayHide ? (
        <div class="px-3">
          <Button onClick={() => setShowHidden((v) => !v)}>
            {showHidden ? "Hide hidden projects" : `Show hidden (${hiddenProjects.length})`}
          </Button>
          {showHidden ? (
            <div class="mt-2 flex flex-col gap-1">
              {hiddenProjects.map((it) => (
                <div key={it.project} class="flex items-center gap-2 border-b border-subtle py-1">
                  <span class="min-w-0 flex-1 truncate text-md text-secondary">{it.name}</span>
                  <Press
                    key={`unhide:${it.project}`}
                    command="session.hide"
                    does={() => page.run("session.hide", { what: { kind: "project", project: it.project }, hidden: false })}
                  >
                    Unhide
                  </Press>
                </div>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}

      <ConversationSearchBox onInfo={setInfoConv} />

      {infoConv ? (
        <Sheet title="Session info" isPhone={isPhone} onClose={() => setInfoConv(null)}>
          <SessionInfo conversation={infoConv} />
        </Sheet>
      ) : null}
    </div>
  );
}

function SpaceRow({ space, row }: { space: Space; row?: ProjectRow }) {
  const page = usePage();
  const open = useViews(sessionsIn(space));
  const maySelect = useMayEver(page.core, "project.select");
  const needs = useViews((views) => needing(views, open));
  return (
    <div class="flex items-center gap-1">
      <div class="min-w-0 flex-1">
        <Row
          lead={<Icon name={row ? "folder" : "now"} class="text-muted" />}
          title={row ? row.name : "Chats"}
          sub={row?.missing ? "Its folder isn't there any more" : row?.branch}
          end={needs ? <Badge tone="warning">{needs}</Badge> : open.length ? <Badge>{open.length}</Badge> : null}
          onClick={space === CHATS ? () => page.toPage("spaces", CHATS) : maySelect ? () => void page.looksInto(space) : undefined}
        />
      </div>
      {row?.missing ? (
        <Press
          key={`forget:${row.project}`}
          command="project.forget_missing"
          label={`Forget ${row.name}`}
          does={() => page.run("project.forget_missing", { which: { projects: [row.project] } })}
        >
          Forget
        </Press>
      ) : null}
    </div>
  );
}

const STATES: { readonly [S in MachineState]: string } = {
  here: "", online: "Online", connecting: "Connecting…", reconnecting: "Reconnecting…", stale: "Not answering", offline: "Offline", updating: "Updating…",
  needs_login: "Needs a login", needs_update: "Needs an update", not_installed: "Deckhand isn't installed", refused: "Lets nobody in", unsupported: "Not supported",
};
/** What else a machine can need is done at the computer itself. */
const RECONNECTS: { readonly [S in MachineState]?: string } = {
  offline: "Connect",
  stale: "Connect",
  refused: "Try again",
  unsupported: "Try again",
};
function Machine({ row }: { row: MachineRow }) {
  const page = usePage();
  const label = RECONNECTS[row.state];
  return (
    <>
      <span class="truncate text-sm text-muted">{row.doing ?? row.problem ?? STATES[row.state]}</span>
      {label ? <Press key={`connect:${row.machine}:${label}`} command="machine.connect" does={() => page.run("machine.connect", { machine: row.machine })}>{label}</Press> : null}
    </>
  );
}

type SessionFilter = "all" | "working" | "waiting" | "pinned";

function matchesFilter(row: SessionRow, filter: SessionFilter): boolean {
  switch (filter) {
    case "working": return row.mark === "working";
    case "waiting": return row.mark === "waiting" || row.mark === "question" || row.mark === "error";
    case "pinned": return row.pinned !== undefined;
    default: return true;
  }
}

function Looked({ space }: { space: Space }) {
  const page = usePage();
  const isPhone = useUi((it) => it.isPhone);
  const mayOpen = useMayEver(page.core, "session.open");
  const mayInfo = useMayEver(page.core, "conversation.info");
  const mayWorktrees = useMayEver(page.core, "worktree.list");
  const projectRow = useViews((views) => (space === CHATS ? undefined : views.projects?.[space]));
  const name = useViews((views) => spaceName(views, space));
  const open = useViews(sessionsIn(space));
  const before = useViews(earlier(space));
  const sub = useViews((views) => [machineName(views, space), space === CHATS ? "" : views.projects?.[space]?.branch].filter(Boolean).join(" · "));
  const epoch = useShown((it) => it.welcome?.store_epoch);

  const [tab, setTab] = useState<"sessions" | "worktrees">("sessions");
  const [filter, setFilter] = useState<SessionFilter>("all");
  const [renaming, setRenaming] = useState(false);
  const [infoConv, setInfoConv] = useState<ConversationId | null>(null);

  useEffect(() => {
    setRenaming(false);
    setInfoConv(null);
    setTab("sessions");
    setFilter("all");
  }, [space, epoch]);

  if (!name) return <Empty>This project isn't listed any more.</Empty>;

  const canWorktrees = Boolean(projectRow?.repository && mayWorktrees);
  const activeTab = tab === "worktrees" && canWorktrees ? "worktrees" : "sessions";
  const filteredOpen = open.filter((it) => matchesFilter(it, filter));

  return (
    <div class="flex flex-col gap-5 p-2">
      <div class="flex flex-col gap-2 px-3">
        <div class="flex flex-wrap items-center gap-2">
          <div class="min-w-0 flex-1">
            <h1 class="truncate text-xl font-semibold">{name}</h1>
            {sub ? <p class="break-words text-sm text-muted">{sub}</p> : null}
          </div>
          {projectRow ? (
            <div class="flex flex-wrap gap-1">
              <May command="project.rename">
                <Button onClick={() => setRenaming((v) => !v)}>{renaming ? "Cancel rename" : "Rename project"}</Button>
              </May>
              <Press
                key={`hide:${projectRow.project}`}
                command="session.hide"
                does={async () => {
                  const still = page.stillHere();
                  const ended = await page.run("session.hide", { what: { kind: "project", project: projectRow.project }, hidden: true });
                  if (ended.end === "ok" && still()) page.toPage("spaces");
                }}
              >
                Hide project
              </Press>
            </div>
          ) : null}
        </div>
        {projectRow && renaming ? (
          <RenameProjectForm key={`${projectRow.project}:${projectRow.name}`} project={projectRow} onDone={() => setRenaming(false)} />
        ) : null}
      </div>

      {canWorktrees ? (
        <div class="flex flex-wrap gap-2 px-3" role="group" aria-label="Project sections">
          <Chip on={activeTab === "sessions"} onClick={() => setTab("sessions")}>Sessions</Chip>
          <Chip on={activeTab === "worktrees"} onClick={() => setTab("worktrees")}>Worktrees</Chip>
        </div>
      ) : null}

      {activeTab === "worktrees" && projectRow ? (
        <Worktrees project={projectRow} />
      ) : (
        <>
          <Section
            title="Open sessions"
            end={<NewButton>New</NewButton>}
          >
            {open.length ? (
              <div class="flex flex-wrap gap-2 px-3 pb-1" role="group" aria-label="Session filters">
                {(["all", "working", "waiting", "pinned"] as const).map((it) => (
                  <Chip key={it} on={filter === it} onClick={() => setFilter(it)}>
                    {it[0].toUpperCase() + it.slice(1)}
                  </Chip>
                ))}
              </div>
            ) : null}
            {filteredOpen.length ? (
              filteredOpen.map((it) => (
                <div key={it.session} class="flex items-center gap-1">
                  <div class="min-w-0 flex-1">
                    <SessionLine row={it} />
                  </div>
                  {it.conversation && mayInfo ? (
                    <Button intent="ghost" icon="file" label={`Session info for ${it.title || "New session"}`} onClick={() => setInfoConv(it.conversation!)} />
                  ) : null}
                  <Press
                    key={`hide:${it.session}`}
                    command="session.hide"
                    intent="ghost"
                    label={`Hide ${it.title || "New session"}`}
                    does={() => page.run("session.hide", { what: { kind: "session", session: it.session }, hidden: true })}
                  >
                    Hide
                  </Press>
                </div>
              ))
            ) : (
              <Empty>{open.length ? "No sessions match this filter." : "None open."}</Empty>
            )}
          </Section>

          <ConversationSearchBox project={space === CHATS ? undefined : space} onInfo={setInfoConv} />

          {before.length ? (
            <Section title="Earlier">
              {before.map((it) => (
                <div key={it.conversation} class="flex items-center gap-1">
                  <div class="min-w-0 flex-1">
                    <Row
                      title={it.title || "Untitled"}
                      sub={nameOf(it.harness)}
                      end={<span class="text-sm text-muted">{ago(it.changed)}</span>}
                      onClick={mayOpen ? () => void page.resumes(it.conversation) : undefined}
                    />
                  </div>
                  {mayInfo ? (
                    <Button intent="ghost" icon="file" label={`Session info for ${it.title || "Untitled"}`} onClick={() => setInfoConv(it.conversation)} />
                  ) : null}
                  <Press
                    key={`hide:${it.conversation}`}
                    command="session.hide"
                    intent="ghost"
                    label={`Hide ${it.title || "Untitled"}`}
                    does={() => page.run("session.hide", { what: { kind: "conversation", conversation: it.conversation }, hidden: true })}
                  >
                    Hide
                  </Press>
                </div>
              ))}
            </Section>
          ) : null}
        </>
      )}

      {infoConv ? (
        <Sheet title="Session info" isPhone={isPhone} onClose={() => setInfoConv(null)}>
          <SessionInfo conversation={infoConv} />
        </Sheet>
      ) : null}
    </div>
  );
}

function RenameProjectForm({ project, onDone }: { project: ProjectRow; onDone: () => void }) {
  const page = usePage();
  const [name, setName] = useState(project.name);
  const [busy, setBusy] = useState(false);
  const trimmed = name.trim();
  const isDirty = trimmed !== project.name;

  useUnsent(page.core, isDirty, () => {
    setName(project.name);
    onDone();
  });

  const submit = async (event: Event) => {
    event.preventDefault();
    if (!trimmed || trimmed === project.name || busy) return;
    setBusy(true);
    try {
      const ended = await page.run("project.rename", { project: project.project, name: trimmed });
      if (ended.end === "ok") onDone();
    } finally {
      setBusy(false);
    }
  };

  return (
    <May command="project.rename">
      <Card>
        <form class="flex flex-wrap gap-2" onSubmit={(e) => void submit(e)}>
          <input
            class={FIELD}
            type="text"
            aria-label="Project name"
            placeholder="Project name"
            value={name}
            readOnly={busy}
            onInput={(e) => setName(e.currentTarget.value)}
          />
          <Button type="submit" intent="primary" isBusy={busy} disabled={!trimmed || trimmed === project.name}>
            Save name
          </Button>
        </form>
      </Card>
    </May>
  );
}

function ConversationSearchBox({ project, onInfo }: { project?: ProjectId; onInfo: (conversation: ConversationId) => void }) {
  const page = usePage();
  const history = useViews((views) => views.history);
  const mayOpen = useMayEver(page.core, "session.open");
  const mayInfo = useMayEver(page.core, "conversation.info");
  const epoch = useShown((it) => it.welcome?.store_epoch);
  const [typed, setTyped] = useState("");
  const [state, setState] = useState<{ status: "idle" } | { status: "searching"; query: string } | { status: "done"; query: string; hits: readonly ConversationId[] } | { status: "error"; query: string; message: string }>({ status: "idle" });
  const serialRef = useRef(0);

  useEffect(() => {
    serialRef.current++;
    setTyped("");
    setState({ status: "idle" });
  }, [project, epoch]);

  const search = async (event: Event) => {
    event.preventDefault();
    const query = typed.trim();
    const serial = ++serialRef.current;
    if (!query) {
      setState({ status: "idle" });
      return;
    }
    setState({ status: "searching", query });
    const ended = await page.core.run("conversation.search", { query, serial, ...(project ? { project } : {}) });
    if (serial !== serialRef.current) return;
    if (ended.end !== "ok") {
      setState({ status: "error", query, message: words(ended) ?? "Search failed." });
      return;
    }
    if (ended.reply.serial !== serial) return;
    setState({ status: "done", query, hits: ended.reply.hits });
  };

  return (
    <May command="conversation.search">
      <Section title="Search conversations">
        <form class="flex gap-2 px-1 pb-1" role="search" onSubmit={(e) => void search(e)}>
          <input
            class={FIELD}
            type="search"
            enterkeyhint="search"
            aria-label="Search conversations"
            placeholder="Search past conversations"
            value={typed}
            onInput={(e) => setTyped(e.currentTarget.value)}
          />
          <Button type="submit" icon="search" label="Search conversations" />
        </form>
        {state.status === "searching" ? <Empty>Searching…</Empty> : null}
        {state.status === "error" ? <Empty>{state.message}</Empty> : null}
        {state.status === "done" ? (
          state.hits.length ? (
            <div class="flex flex-col">
              {state.hits.map((id) => {
                const row: ConversationRow | undefined = history?.[id];
                const title = row?.title || id;
                return (
                  <div key={id} class="flex items-center gap-1">
                    <div class="min-w-0 flex-1">
                      <Row
                        title={title}
                        sub={row ? nameOf(row.harness) : undefined}
                        end={row ? <span class="text-sm text-muted">{ago(row.changed)}</span> : null}
                        onClick={mayOpen ? () => void page.resumes(id) : undefined}
                      />
                    </div>
                    {mayInfo ? <Button intent="ghost" icon="file" label={`Session info for ${title}`} onClick={() => onInfo(id)} /> : null}
                  </div>
                );
              })}
            </div>
          ) : (
            <Empty>Nothing matches “{state.query}”.</Empty>
          )
        ) : null}
      </Section>
    </May>
  );
}
