// The small things that every screen is made of.

import type { ComponentChildren, ComponentProps } from "preact";
import { useState } from "preact/hooks";
import type { CommandName, Mark, SessionRow, TabRow, Views } from "../../net/protocol.ts";
import { ago as since, Badge, Button, cx, harnessName as nameOf, Row, type Tone } from "../../ui/kit.tsx";
import { useGoes, usePage, useViews } from "../app/context.ts";
import { agentOf, machineName, spaceName, spaceOf } from "../store/select.ts";
import { useMayEver } from "../use.ts";

const MARKS: { readonly [M in Mark]: { readonly word: string; readonly tone: Tone; readonly dot: string } | null } = {
  waiting: { word: "Waiting for you", tone: "warning", dot: "bg-warning" },
  error: { word: "Error", tone: "danger", dot: "bg-danger" },
  unseen: { word: "Finished", tone: "success", dot: "bg-success" },
  question: { word: "Has a question", tone: "warning", dot: "bg-warning" },
  working: { word: "Working", tone: "info", dot: "bg-info animate-pulse" },
  exited: { word: "Ended", tone: "plain", dot: "border border-strong" },
  quiet: null,
};
export const wordOf = (mark: Mark): string => MARKS[mark]?.word ?? "";
export function MarkBadge({ mark }: { mark: Mark }) {
  const it = MARKS[mark];
  return it && <Badge tone={it.tone}>{it.word}</Badge>;
}
export function Dot({ mark }: { mark: Mark }) {
  const it = MARKS[mark];
  return <span class={cx("size-2 shrink-0 rounded-full", it?.dot)} role={it ? "img" : undefined} aria-label={it?.word} />;
}
/** What a tab is called, wherever it is. */
export const tabName = ({ tab, title, shows }: TabRow) => (views: Views): string => title || nameOf(agentOf(views, tab)?.harness) || shows.kind;
export const ago = (at: number | undefined): string => since(at && at / 1000);
export { nameOf };

/** Only for a browser that may ever do this. */
export const May = ({ command, children }: { command: CommandName; children: ComponentChildren }) => (useMayEver(usePage().core, command) ? <>{children}</> : null);
type Look = Omit<ComponentProps<typeof Button>, "onClick" | "busy" | "isBusy">;
/** A button that does something at the core. It isn't there for a browser that may not run `command`, and can't be pressed
 *  again before the first time has ended. */
export function Press({ command, does, ...look }: Look & { command: CommandName; does: () => Promise<unknown> }) {
  const [isBusy, set] = useState(false);
  const press = () => {
    set(true);
    void does().finally(() => set(false));
  };
  return <May command={command}><Button {...look} isBusy={isBusy} onClick={press} /></May>;
}

/** Where a session is, and what works in it. */
export const about = ({ session, main, ...row }: SessionRow) => (views: Parameters<typeof spaceName>[0]): string =>
  [spaceName(views, spaceOf(row)), nameOf(agentOf(views, main)?.harness), machineName(views, session)].filter(Boolean).join(" · ");
export function SessionLine({ row, isOn }: { row: SessionRow; isOn?: boolean }) {
  const goes = useGoes(row.session), sub = useViews(about(row));
  return (
    <Row on={isOn} lead={<Dot mark={row.mark} />} title={row.title || "New session"} sub={sub} end={<span class="text-sm text-muted">{ago(row.used ?? row.created)}</span>} onClick={goes} />
  );
}
