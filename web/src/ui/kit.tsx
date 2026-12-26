// The page's few controls, in the theme's own tokens. Every control is at least 44 x 44 px
// (min-h-11 min-w-11: the spacing step is 4 px), and smaller only where the pointer is fine and
// the page is wide (the fine: variant, app.css). tests/ui.test.ts holds every screen to it.

import type { ComponentChildren, JSX } from "preact";
import { useEffect, useRef } from "preact/hooks";
import { useApp } from "../store/hooks.ts";
import { pending } from "../store/select.ts";
import type { SessionRow, TabRow } from "../store/types.ts";
import { Icon, type IconName } from "../app/icons.tsx";

export const TAP = "min-h-11 min-w-11 fine:min-h-8 fine:min-w-8";
export const cx = (...xs: (string | false | null | undefined)[]) => xs.filter(Boolean).join(" ");

const BASE = `${TAP} inline-flex shrink-0 cursor-pointer select-none items-center justify-center gap-2 rounded-md touch-manipulation disabled:cursor-default disabled:opacity-50`;
const INTENT = {
  primary: "border border-transparent bg-accent-primary px-4 font-semibold text-on-accent hover:bg-accent-hover active:bg-accent-active",
  plain: "border border-default bg-elevated px-4 text-primary hover:bg-hover active:bg-active",
  danger: "border border-default bg-danger-subtle px-4 text-danger hover:bg-hover active:bg-active",
  ghost: "border border-transparent px-2 text-secondary hover:bg-hover active:bg-active",
};

type ButtonProps = Omit<JSX.HTMLAttributes<HTMLButtonElement>, "icon"> & {
  intent?: keyof typeof INTENT;
  icon?: IconName;
  label?: string; // the accessible name of an icon alone
  busy?: string; // the command key it waits for (Client.run)
  isBusy?: boolean; // the same, said by whoever draws it (page/)
  disabled?: boolean;
  type?: "button" | "submit";
  children?: ComponentChildren;
};
export function Button({ intent = "plain", icon, label, busy = "", isBusy, disabled, children, class: cls, ...rest }: ButtonProps) {
  const waiting = useApp(pending(busy)) || !!isBusy;
  return (
    <button type="button" {...rest} class={cx(BASE, "text-md", INTENT[intent], waiting && "animate-pulse", cls as string)} aria-label={label} title={label} aria-busy={waiting || undefined} disabled={disabled || waiting}>
      {icon ? <Icon name={icon} size={18} /> : null}
      {children}
    </button>
  );
}

// A whole row to tap: what it is, a line under it, and what stands at its end. Without `onClick` it is only to be read.
export function Row(props: { title: ComponentChildren; sub?: ComponentChildren; lead?: ComponentChildren; end?: ComponentChildren; on?: boolean; onClick?: () => void; label?: string }) {
  const Tag = (props.onClick ? "button" : "div") as "button";
  return (
    <Tag
      type={props.onClick && "button"}
      onClick={props.onClick}
      aria-label={props.label}
      aria-current={props.on ? "true" : undefined}
      class={cx("flex min-h-11 w-full min-w-11 items-center gap-3 rounded-md px-3 py-1.5 text-left fine:min-h-8", props.onClick && "cursor-pointer touch-manipulation hover:bg-hover active:bg-active", props.on && "bg-selected")}
    >
      {props.lead}
      <span class="flex min-w-0 flex-1 flex-col">
        <span class="truncate text-md text-primary">{props.title}</span>
        {props.sub ? <span class="truncate text-sm text-muted">{props.sub}</span> : null}
      </span>
      {props.end}
    </Tag>
  );
}

export function Chip({ on, onClick, children }: { on?: boolean; onClick: () => void; children: ComponentChildren }) {
  return (
    <button type="button" aria-pressed={!!on} onClick={onClick} class={cx(BASE, "border px-3 text-sm", on ? "border-strong bg-selected text-primary" : "border-default text-secondary hover:bg-hover")}>
      {children}
    </button>
  );
}

export const FIELD = "min-h-11 min-w-11 w-full rounded-md border border-default bg-input px-3 py-2 text-input text-primary placeholder:text-muted focus:border-focus focus:outline-none fine:min-h-8 fine:py-1 fine:text-md";

export function Section(props: { title: string; count?: number; end?: ComponentChildren; children: ComponentChildren }) {
  return (
    <section class="flex flex-col gap-1" aria-label={props.title}>
      <div class="flex items-center gap-2 px-3">
        <h2 class="text-sm font-semibold text-secondary">{props.title}</h2>
        {props.count ? <Badge>{props.count}</Badge> : null}
        <span class="flex-1" />
        {props.end}
      </div>
      {props.children}
    </section>
  );
}

export function Card({ children, class: cls }: { children: ComponentChildren; class?: string }) {
  return <div class={cx("flex flex-col gap-3 rounded-lg border border-default bg-panel p-3", cls)}>{children}</div>;
}

const TONE = {
  plain: "bg-subtle text-secondary",
  warning: "bg-warning-subtle text-warning",
  danger: "bg-danger-subtle text-danger",
  success: "bg-success-subtle text-success",
  info: "bg-info-subtle text-info",
};
export type Tone = keyof typeof TONE;
export function Badge({ tone = "plain", children }: { tone?: Tone; children: ComponentChildren }) {
  return <span class={cx("inline-flex min-w-5 shrink-0 items-center justify-center rounded-full px-1.5 py-0.5 text-xs font-semibold", TONE[tone])}>{children}</span>;
}

export const Empty = ({ children }: { children: ComponentChildren }) => <p class="px-3 py-2 text-md text-muted">{children}</p>;

// A session's or tab's state, in words for a screen reader too.
type StateOf = Pick<SessionRow, "waiting" | "question" | "error" | "working" | "unseen" | "done">;
export function stateOf(x: StateOf): { word: string; tone: Tone; dot: string } | null {
  if (x.waiting) return { word: "Waiting for you", tone: "warning", dot: "bg-warning" };
  if (x.error) return { word: "Error", tone: "danger", dot: "bg-danger" };
  if (x.question) return { word: "Has a question", tone: "warning", dot: "bg-warning" };
  if (x.working) return { word: "Working", tone: "info", dot: "bg-info animate-pulse" };
  if (x.unseen || x.done) return { word: "Finished", tone: "success", dot: "bg-success" };
  return null;
}
export const tabState = (t: TabRow) => stateOf({ ...t, working: t.agent === "working", error: t.agent === "error" });
export function Dot({ of }: { of: StateOf }) {
  const s = stateOf(of);
  return <span class={cx("size-2 shrink-0 rounded-full", s ? s.dot : "bg-transparent")} role={s ? "img" : undefined} aria-label={s?.word} />;
}

const HARNESS: Record<string, string> = { pi: "pi", claude: "Claude Code", codex: "Codex", agy: "Antigravity", antigravity: "Antigravity", copilot: "Copilot", files: "Files" };
export const harnessName = (h: string | undefined) => HARNESS[h ?? ""] ?? h ?? "";

// "2m", "3h", "4d" since a time in Unix seconds; "" when not known.
export function ago(at: number | undefined, now = Date.now()): string {
  if (!at) return "";
  const s = Math.max(0, Math.floor(now / 1000 - at));
  return s < 60 ? "now" : s < 3600 ? `${Math.floor(s / 60)}m` : s < 86400 ? `${Math.floor(s / 3600)}h` : `${Math.floor(s / 86400)}d`;
}

// A panel over the page: up from the bottom on a phone, a dialog on a wide page. The keyboard goes
// into it, Escape and the space around it close it, and the keyboard goes back.
export function Sheet(props: { title: string; onClose: () => void; children: ComponentChildren; side?: boolean; isPhone?: boolean }) {
  const profile = useApp((s) => s.ui.profile), compact = props.isPhone ?? profile === "compact";
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const had = document.activeElement as HTMLElement | null;
    box.current?.focus();
    return () => had?.focus?.();
  }, []);
  return (
    <div
      class={cx("fixed inset-x-0 top-0 z-30 flex h-(--vvh) bg-overlay", compact ? "items-end" : props.side ? "justify-end" : "items-start justify-center pt-[10vh]")}
      onMouseDown={(e) => e.target === e.currentTarget && props.onClose()}
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        e.stopPropagation();
        props.onClose();
      }}
    >
      <div
        ref={box}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={props.title}
        class={cx(
          "flex flex-col gap-2 border-default bg-panel shadow-high outline-none",
          compact ? "max-h-[88%] w-full animate-rise rounded-t-lg border-t pb-(--safe-bottom)" : props.side ? "h-full w-full max-w-md border-l" : "max-h-[76vh] w-full max-w-lg rounded-lg border",
        )}
      >
        <header class="flex items-center gap-2 px-3 pt-2">
          <h1 class="flex-1 truncate text-lg font-semibold">{props.title}</h1>
          <Button intent="ghost" icon="close" label="Close" onClick={props.onClose} />
        </header>
        <div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto overscroll-contain px-2 pb-3">{props.children}</div>
      </div>
    </div>
  );
}
