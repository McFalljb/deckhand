// A new session: where, and then which agent with which account, as the core offers them there.

import type { ComponentChildren } from "preact";
import { useState } from "preact/hooks";
import type { AccountName, StartRow, StartState, Views } from "../../net/protocol.ts";
import { Badge, Button, Empty, Row, Section } from "../../ui/kit.tsx";
import { Icon } from "../../app/icons.tsx";
import { useHost, usePage, usePlace, useShown, useSpace, useViews } from "../app/context.ts";
import { keyOf } from "../store/page.ts";
import { CHATS, machineIn, machineName, projects, spaceName, spaceOf, type Picked, type Space } from "../store/select.ts";
import { useMayEver } from "../use.ts";
import { May } from "./look.tsx";

export function NewButton({ children }: { children: ComponentChildren }) {
  const page = usePage();
  return <May command="agent.start"><Button icon="plus" onClick={() => page.opens("new")}>{children}</Button></May>;
}

/** What can be started there. What a project chose goes before what holds on its machine. `undefined`: that isn't known yet. */
export const startsIn = (space: Space) => ({ start }: Views): readonly StartRow[] | undefined => {
  const machine = machineIn(space), rows = start?.projects.find((it) => it.project === space)?.rows ?? (machine ? start?.machines?.find((it) => it.machine === machine)?.rows : start?.everywhere);
  return rows && [...rows].sort((a, b) => Number(b.harness === start?.last) - Number(a.harness === start?.last));
};

export function NewSession() {
  const page = usePage(), mayStart = useMayEver(page.core, "agent.start"), place = usePlace(), looked = useSpace(), session = useViews((views) => views.sessions?.[place?.session!]), projects = useViews((views) => views.projects);
  const [picked, picks] = useState(() => { const from = session ? spaceOf(session) : looked; return from && pick(from, projects); });
  // (at the link, so that this stays true when the drawer is closed and opened again)
  const isStarting = useShown(({ open }) => [...open.values()].some((it) => it.command === "agent.start"));
  const name = useViews((views) => (picked ? spaceName(views, picked.space) : "")), starts = useViews((views) => (picked ? startsIn(picked.space)(views) : undefined));
  if (!picked || !name) return <Where picks={picks} />;
  const accountsOf = ({ account, accounts = [] }: StartRow) => (account ? [account, ...accounts.filter((it) => it !== account)] : accounts.length ? accounts : [undefined]);
  const all = starts?.flatMap((row) => accountsOf(row).map((account) => ({ row, account, act: ["starts", { ...picked, harness: row.harness, account, model: row.model, asks: !row.skips_permissions }] as const })));
  return (
    <Section title={`In ${name}`} end={<Button onClick={() => picks(null)}>Change</Button>}>
      {isStarting ? <Empty>An agent is being started…</Empty> : null}
      {starts ? null : <Empty>It isn't known yet what can be started there.</Empty>}
      {starts?.length === 0 ? <Empty>No agent is installed there.</Empty> : null}
      {all?.map(({ act, row, account }) => <Start key={keyOf(act)} row={row} account={account} begins={isStarting || !mayStart ? undefined : () => page.does(act)} />)}
    </Section>
  );
}
const pick = (space: Space, projects: Views["projects"]): Picked => ({ space, revision: space === CHATS ? undefined : projects?.[space]?.launch_revision });
function Where({ picks }: { picks: (it: Picked) => void }) {
  const all = useViews(projects), machineOf = useViews((views) => Object.fromEntries(all.map(({ project }) => [project, machineName(views, project)])));
  return (
    <Section title="Where">
      <Row lead={<Icon name="now" class="text-muted" />} title="Chats" sub="Without a project" onClick={() => picks({ space: CHATS })} />
      {all.map(({ project, name, missing, launch_revision: revision }) => <Row key={`${project} ${revision}`} lead={<Icon name="folder" class="text-muted" />} title={name} sub={missing ? "Its folder isn't there any more" : machineOf[project]} onClick={missing ? undefined : () => picks({ space: project, revision })} />)}
    </Section>
  );
}

const STATES: { readonly [S in StartState]: string } = { ready: "", looking: "Deckhand still looks for it", missing: "Isn't installed", too_old: "Is too old" };
/** `begins`: not there while one is being started, or if this browser may not. */
function Start({ row, account, begins }: { row: StartRow; account?: AccountName; begins?: () => void }) {
  const host = useHost(), { name, state, model, needs, skips_permissions } = row, isReady = state === "ready" && !needs;
  const why = [STATES[state], needs, state === "ready" || state === "looking" ? "" : `see to it on ${host}`].filter(Boolean).join(": ");
  return <Row lead={<Icon name="plus" class="text-muted" />} title={[name, account].filter(Boolean).join(" · ")} sub={isReady ? model : why} end={skips_permissions ? <Badge tone="warning">Doesn't ask</Badge> : null} onClick={isReady ? begins : undefined} />;
}
