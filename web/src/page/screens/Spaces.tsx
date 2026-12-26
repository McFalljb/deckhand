// Spaces: the projects of every machine and the chats, and one of them looked into: its open sessions and the earlier ones.

import type { MachineRow, MachineState, ProjectRow } from "../../net/protocol.ts";
import { Badge, Empty, Row, Section } from "../../ui/kit.tsx";
import { Icon } from "../../app/icons.tsx";
import { useHost, usePage, useSpace, useViews } from "../app/context.ts";
import { CHATS, earlier, isOn, machineName, needing, projects, sessionsIn, spaceName, type Space } from "../store/select.ts";
import { useMayEver } from "../use.ts";
import { NewButton } from "./NewSession.tsx";
import { ago, nameOf, Press, SessionLine } from "./look.tsx";

export function Spaces() {
  const space = useSpace();
  return space ? <Looked key={space} space={space} /> : <All />;
}

function All() {
  const all = useViews(projects), machines = useViews((views) => views.workspaces?.machines ?? []);
  const those = (machine: MachineRow | null) => all.filter(isOn(machine)).map((it) => <SpaceRow key={it.project} space={it.project} row={it} />);
  return (
    <div class="flex flex-col gap-5 p-2">
      <Section title={useHost()}>
        <SpaceRow space={CHATS} />
        {those(null)}
      </Section>
      {machines.map((it) => <Section key={it.machine} title={it.name} end={<Machine row={it} />}>{those(it)}</Section>)}
    </div>
  );
}
function SpaceRow({ space, row }: { space: Space; row?: ProjectRow }) {
  const page = usePage(), open = useViews(sessionsIn(space)), maySelect = useMayEver(page.core, "project.select"), needs = useViews((views) => needing(views, open));
  return (
    <Row
      lead={<Icon name={row ? "folder" : "now"} class="text-muted" />}
      title={row ? row.name : "Chats"}
      sub={row?.missing ? "Its folder isn't there any more" : row?.branch}
      end={needs ? <Badge tone="warning">{needs}</Badge> : open.length ? <Badge>{open.length}</Badge> : null}
      onClick={space === CHATS ? () => page.toPage("spaces", CHATS) : maySelect ? () => void page.looksInto(space) : undefined}
    />
  );
}

const STATES: { readonly [S in MachineState]: string } = {
  here: "", online: "Online", connecting: "Connecting…", reconnecting: "Reconnecting…", stale: "Not answering", offline: "Offline", updating: "Updating…",
  needs_login: "Needs a login", needs_update: "Needs an update", not_installed: "Deckhand isn't installed", refused: "Lets nobody in", unsupported: "Not supported",
};
/** What else a machine can need is done at the computer itself. */
const CONNECTS: readonly MachineState[] = ["stale", "offline", "refused"];
function Machine({ row }: { row: MachineRow }) {
  const page = usePage();
  return (
    <>
      <span class="truncate text-sm text-muted">{row.doing ?? row.problem ?? STATES[row.state]}</span>
      {CONNECTS.includes(row.state) ? <Press command="machine.connect" does={() => page.run("machine.connect", { machine: row.machine })}>Connect</Press> : null}
    </>
  );
}

function Looked({ space }: { space: Space }) {
  const page = usePage(), mayOpen = useMayEver(page.core, "session.open"), name = useViews((views) => spaceName(views, space)), open = useViews(sessionsIn(space)), before = useViews(earlier(space));
  const sub = useViews((views) => [machineName(views, space), space === CHATS ? "" : views.projects?.[space]?.branch].filter(Boolean).join(" · "));
  if (!name) return <Empty>This project isn't listed any more.</Empty>;
  return (
    <div class="flex flex-col gap-5 p-2">
      <div class="flex flex-col gap-1 px-3">
        <h1 class="truncate text-xl font-semibold">{name}</h1>
        {sub ? <p class="break-words text-sm text-muted">{sub}</p> : null}
      </div>
      <Section title="Open sessions" end={<NewButton>New</NewButton>}>{open.length ? open.map((it) => <SessionLine key={it.session} row={it} />) : <Empty>None open.</Empty>}</Section>
      {before.length ? (
        <Section title="Earlier">
          {before.map((it) => (
            <Row key={it.conversation} title={it.title || "Untitled"} sub={nameOf(it.harness)} end={<span class="text-sm text-muted">{ago(it.changed)}</span>} onClick={mayOpen ? () => void page.resumes(it.conversation) : undefined} />
          ))}
        </Section>
      ) : null}
    </div>
  );
}
