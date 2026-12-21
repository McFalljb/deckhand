// A new session: which workspace, then which agent, as the Mac's own picker offers them (the state
// stream's web section).

import { useState } from "preact/hooks";
import { useClient } from "../app/ctx.ts";
import { useApp } from "../store/hooks.ts";
import type { WebNewChoice } from "../state.ts";
import type { State } from "../store/types.ts";
import { Button, Empty, Row, Section } from "../ui/kit.tsx";
import { Icon } from "../app/icons.tsx";

const NONE: WebNewChoice[] = [];
export const choicesFor = (project: number) => (s: State): { rows: WebNewChoice[]; note: string } => {
  const p = s.workspaces.items?.find((x) => x.id === project);
  const c = s.replica.choices.find((x) => x.machine === (p?.machine ?? 0));
  if (!p || !c) return { rows: NONE, note: "" };
  return { rows: c.project_rows?.find((r) => r.project === project)?.rows ?? (p.group === "chats" ? c.chats : c.projects), note: c.note };
};

export function NewSession() {
  const client = useClient();
  const projects = useApp((s) => s.workspaces.items) ?? [];
  const from = useApp((s) => s.ui.project || s.desk.session_project || 0);
  const [picked, setPicked] = useState(from);
  const project = projects.find((p) => p.id === picked);
  const { rows, note } = useApp(choicesFor(picked), (a, b) => a.rows === b.rows && a.note === b.note);
  if (!project) {
    return (
      <Section title="Where">
        {projects.filter((p) => p.listed !== false).map((p) => <Row key={p.id} lead={<Icon name={p.group === "chats" ? "now" : "folder"} class="text-muted" />} title={p.display} onClick={() => setPicked(p.id)} />)}
        {projects.length ? null : <Empty>No projects yet.</Empty>}
      </Section>
    );
  }
  const start = (c: WebNewChoice) =>
    void client.open(c.harness === "pi" ? { type: "new_chat", project_id: picked } : { type: "new_claude_session", project_id: picked, harness: c.harness, account: c.account ?? "" }, "new");
  return (
    <Section title={`In ${project.display}`} end={<Button onClick={() => setPicked(0)}>Change</Button>}>
      {rows.length ? rows.map((c) => <Row key={`${c.harness}:${c.account ?? ""}`} lead={<Icon name="plus" class="text-muted" />} title={c.label} onClick={() => start(c)} />) : <Empty>{note || "No agent is installed there."}</Empty>}
    </Section>
  );
}
