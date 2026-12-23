// Spaces: the workspaces of every machine, and one looked into: its open sessions, the
// conversations to resume and its files.

import { useClient } from "../app/ctx.ts";
import { shallow, useApp } from "../store/hooks.ts";
import { machineName, openSessions, pickable, projectCwd } from "../store/select.ts";
import type { MachineRow, ProjectRow } from "../store/types.ts";
import { ago, Badge, Button, Empty, harnessName, Row, Section } from "../ui/kit.tsx";
import { Icon } from "../app/icons.tsx";
import { Files } from "./Files.tsx";
import { SessionLine } from "./Now.tsx";

export function Spaces() {
  const project = useApp((s) => s.ui.project);
  return project ? <Space id={project} /> : <SpaceList />;
}

function SpaceList() {
  const items = useApp((s) => s.workspaces.items) ?? [];
  const machines = useApp((s) => s.workspaces.machines) ?? [];
  const rank = (p: ProjectRow) => (p.pinned ? p.pin_index ?? 0 : 1e6);
  const of = (machine: number) => items.filter((p) => p.machine === machine && pickable(p)).sort((a, b) => rank(a) - rank(b));
  const host = useApp((s) => s.connection.host);
  return (
    <div class="flex flex-col gap-5 p-2">
      <Section title={host || "Workspaces"}>
        {of(0).map((p) => <SpaceRow key={p.id} p={p} />)}
        {of(0).length ? null : <Empty>No projects yet. Add one in Deckhand on that machine.</Empty>}
      </Section>
      {machines.filter((m) => m.no !== 0).map((m) => (
        <Section key={m.no} title={m.name} end={<MachineEnd m={m} />}>
          {of(m.no).map((p) => <SpaceRow key={p.id} p={p} />)}
        </Section>
      ))}
    </div>
  );
}

// What a machine's own button does (settings_files.odin machine_action_label): these reconnect it;
// Install, Update and Log in are the Mac's.
const RECONNECTS = ["Connect", "Take back", "Try again"];
function MachineEnd({ m }: { m: MachineRow }) {
  const client = useClient();
  const key = `machine:${m.no}`;
  return (
    <>
      <span class="truncate text-sm text-muted">{m.label || m.status}</span>
      {RECONNECTS.includes(m.action ?? "") && client.can("machine_connect") ? <Button busy={key} onClick={() => void client.run({ type: "machine_connect", no: m.no }, { key })}>{m.action}</Button> : null}
    </>
  );
}

function SpaceRow({ p }: { p: ProjectRow }) {
  const client = useClient();
  const open = useApp((s) => openSessions(s).filter((x) => x.project === p.id).length);
  const needs = useApp((s) => openSessions(s).filter((x) => x.project === p.id && x.attention_tier === "needs_you").length);
  return (
    <Row
      title={p.display}
      lead={<Icon name={p.group === "chats" ? "now" : "folder"} class="text-muted" />}
      end={needs ? <Badge tone="warning">{needs}</Badge> : open ? <Badge>{open}</Badge> : null}
      onClick={() => {
        client.space(p.id);
        void client.run({ type: "select_project", project_id: p.id }, { quiet: true });
      }}
    />
  );
}

function Space({ id }: { id: number }) {
  const client = useClient();
  const row = useApp((s) => s.workspaces.items?.find((p) => p.id === id));
  const open = useApp((s) => openSessions(s).filter((x) => x.project === id), shallow);
  const history = useApp((s) => [...(s.sessions.history ?? []), ...(s.sessions.chat_history ?? [])].filter((h) => h.project_id === id && !h.hidden && !h.gone), shallow);
  const machine = useApp(machineName(row?.machine ?? 0));
  const cwd = useApp(projectCwd(id));
  if (!row) return <Empty>This workspace is not listed any more.</Empty>;
  return (
    <div class="flex flex-col gap-5 p-2">
      <div class="flex flex-col gap-1 px-3">
        <h1 class="truncate text-xl font-semibold">{row.display}</h1>
        {cwd || machine ? <p class="break-all text-sm text-muted">{[machine, cwd].filter(Boolean).join(" · ")}</p> : null}
      </div>
      <Section title="Open sessions" end={<Button icon="plus" onClick={() => client.drawer("new")}>New</Button>}>
        {open.length ? open.map((r) => <SessionLine key={r.id} row={r} />) : <Empty>None open.</Empty>}
      </Section>
      {history.length ? (
        <Section title="Earlier">
          {history.map((h) => (
            <Row
              key={h.id}
              title={h.title || "Untitled"}
              sub={harnessName(h.harness)}
              end={<span class="text-sm text-muted">{ago(h.updated_ts)}</span>}
              onClick={() => void client.open({ type: "open_session", project_id: id, pi_session_id: h.id })}
            />
          ))}
        </Section>
      ) : null}
      {cwd && row.machine === 0 ? <Section title="Files"><Files root={cwd} /></Section> : null}
    </div>
  );
}
