// The small things that every screen is made of.

import type { ComponentChildren, ComponentProps } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import type { Runs } from "../../net/core.ts";
import type { CommandName, Commands, Mark, SessionRow, TabRow, Tone as CoresTone, Views } from "../../net/protocol.ts";
import type { Ended } from "../../net/requests.ts";
import { ago as since, Badge, Button, cx, Empty, harnessName as nameOf, Row, type Tone } from "../../ui/kit.tsx";
import { useGoes, usePage, useShown, useViews } from "../app/context.ts";
import { keyOf } from "../store/page.ts";
import { agentOf, machineName, sessionStyles, spaceName, spaceOf } from "../store/select.ts";
import { useCan, useMayEver } from "../use.ts";
import { words } from "../words.ts";

export const TONES: { readonly [T in CoresTone]: Tone } = { neutral: "plain", accent: "info", success: "success", warning: "warning", danger: "danger", info: "info" };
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
/** A button that does something. It isn't there for a browser that may not run `command`, if it needs one, and can't be pressed
 *  again before the first time has ended. */
export function Press({ command, does, ...look }: Look & { command?: CommandName; does: () => Promise<unknown> }) {
  const [isBusy, set] = useState(false);
  const press = () => {
    set(true);
    void does().finally(() => set(false));
  };
  const button = <Button {...look} isBusy={isBusy} onClick={press} />;
  return command ? <May command={command}>{button}</May> : button;
}

/** Changing the target under a finger replaces the whole button, including its busy state. */
export function Run<C extends Runs>({ command, args, ...look }: Look & { command: C; args: Commands[C]["arguments"] }) {
  const page = usePage();
  return <Press key={keyOf(["run", command, args])} command={command} does={() => page.run(command, args)} {...look} />;
}

/** Where a session is, and what works in it. */
export const about = ({ session, main, ...row }: SessionRow) => (views: Parameters<typeof spaceName>[0]): string =>
  [spaceName(views, spaceOf(row)), nameOf(agentOf(views, main)?.harness), machineName(views, session)].filter(Boolean).join(" · ");
export function SessionTitle({ row }: { row: SessionRow }) {
  const style = useViews((views) => sessionStyles(views).get(row.session));
  return <>{row.title || "New session"}{style?.icon || style?.color ? <span class="ml-1" style={{ color: style.color }}>{style.icon || "●"}</span> : null}</>;
}
export function SessionLine({ row, isOn }: { row: SessionRow; isOn?: boolean }) {
  const goes = useGoes(row.session), sub = useViews(about(row));
  return (
    <Row on={isOn} lead={<Dot mark={row.mark} />} title={<SessionTitle row={row} />} sub={sub} end={<span class="text-sm text-muted">{ago(row.used ?? row.created)}</span>} onClick={goes} />
  );
}

/** What the core answers to a question that changes nothing: asked again for other `args`, when `since` moves, and over each new link.
 *  An answer is of one asking, so while a new one runs an older one isn't here. Until then, and if it couldn't be read, that is said. */
export function Read<C extends Runs>({ command, args, since, children }: { command: C; args: Commands[C]["arguments"]; since?: unknown; children: (reply: Commands[C]["reply"]) => ComponentChildren }) {
  const { core } = usePage(), may = useCan(core, command), no = useShown((it) => it.link.no), asking = useRef("");
  // (without a link the last one stays to be read)
  if (may) asking.current = JSON.stringify([command, args, since, no]);
  const [got, set] = useState<{ readonly asking: string; readonly ended: Ended<C> } | null>(null), { current } = asking;
  useEffect(() => {
    let isOver = !may;
    if (may) void core.run(command, args).then((ended) => isOver || set({ asking: current, ended }));
    return () => void (isOver = true);
  }, [core, may, current]);
  if (got?.asking !== current) return <Empty>Reading…</Empty>;
  return <>{got.ended.end === "ok" ? children(got.ended.reply) : <Empty>{words(got.ended) ?? "The answer to that was lost."}</Empty>}</>;
}
