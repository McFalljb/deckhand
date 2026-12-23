// What stands over the page whatever it shows: the confirmation bar, a close that asks about its
// comments, a link or text the core or a terminal hands over, and toasts.

import { useEffect, useRef } from "preact/hooks";
import { useApp } from "../store/hooks.ts";
import { tabRow } from "../store/select.ts";
import type { Overlay } from "../store/types.ts";
import { Button, cx, FIELD, Sheet, TAP } from "../ui/kit.tsx";
import { useClient } from "./ctx.ts";

// The oldest confirmation waiting for the user (another caller's command that asks first).
export function ConfirmBar() {
  const client = useClient();
  const list = useApp((s) => s.replica.confirmations);
  const epoch = useApp((s) => s.connection.epoch);
  const c = list[0];
  if (!c) return null;
  return (
    <div role="alertdialog" aria-label="Confirm" class="fixed inset-x-2 bottom-[calc(var(--safe-bottom)+8px)] z-50 mx-auto flex max-w-2xl flex-wrap items-center gap-2 rounded-lg border border-strong bg-elevated p-3 shadow-high">
      <p class="line-clamp-4 min-w-0 flex-[1_1_220px] text-md">{c.summary}{list.length > 1 ? ` (+${list.length - 1})` : ""}</p>
      <Button onClick={() => void client.run({ type: "cancel_confirmation", token: c.token })}>Cancel</Button>
      <Button intent="primary" onClick={() => client.confirm(c, epoch)}>Confirm</Button>
    </div>
  );
}

export function Toasts() {
  const items = useApp((s) => s.ui.toasts);
  return (
    <div class="pointer-events-none fixed inset-x-3 bottom-[calc(var(--safe-bottom)+72px)] z-50 flex flex-col items-center gap-2" role="status" aria-live="polite">
      {items.map((t) => (
        <div key={t.id} class={cx("max-w-md animate-rise break-words rounded-md border bg-elevated px-3 py-2 text-md shadow-medium", t.err ? "border-strong text-danger" : "border-default text-primary")}>{t.text}</div>
      ))}
    </div>
  );
}

// A link from a terminal or the core: shown, and opened only on a tap (a program printed it).
export function safeUrl(url: string): string {
  try {
    const u = new URL(url);
    return u.protocol === "http:" || u.protocol === "https:" ? u.href : "";
  } catch {
    return "";
  }
}
function LinkSheet({ url }: { url: string }) {
  const client = useClient();
  const close = () => client.overlay({ link: null });
  const safe = safeUrl(url);
  return (
    <Sheet title="Open this link?" onClose={close}>
      <p class="break-all rounded-md bg-subtle p-3 font-mono text-code">{url}</p>
      <div class="flex justify-end gap-2">
        <Button onClick={() => client.overlay({ link: null, copy: url })}>Copy</Button>
        {safe ? (
          <a class={cx(TAP, "inline-flex items-center justify-center rounded-md bg-accent-primary px-4 font-semibold text-on-accent")} href={safe} target="_blank" rel="noopener noreferrer" onClick={close}>
            Open
          </a>
        ) : null}
      </div>
    </Sheet>
  );
}

// A page that is not a secure context has no clipboard of its own: the text, selected, with a Copy
// button (execCommand works on a tap); it can always be copied by hand.
function CopySheet({ text }: { text: string }) {
  const client = useClient();
  const area = useRef<HTMLTextAreaElement>(null);
  const close = () => client.overlay({ copy: null });
  const byHand = () => client.toast("Select the text and copy it by hand", true);
  const done = () => {
    client.toast("Copied");
    close();
  };
  const copy = () => {
    if (navigator.clipboard && window.isSecureContext) return void navigator.clipboard.writeText(text).then(done, byHand);
    area.current?.select();
    if (document.execCommand("copy")) done();
    else byHand();
  };
  return (
    <Sheet title="Copy" onClose={close}>
      <textarea ref={area} class={cx(FIELD, "font-mono")} readOnly value={text} rows={6} aria-label="Text to copy" />
      <div class="flex justify-end">
        <Button intent="primary" onClick={copy}>Copy</Button>
      </div>
    </Sheet>
  );
}

// A terminal's text to select from (a drag on a touch terminal scrolls, it never selects). The
// selection is kept as it changes: the tap on Copy may clear it first.
function SelectSheet({ text }: { text: string }) {
  const client = useClient();
  const pre = useRef<HTMLPreElement>(null);
  const picked = useRef("");
  useEffect(() => {
    const el = pre.current!;
    el.scrollTop = el.scrollHeight; // the newest line
    const changed = () => {
      const sel = document.getSelection();
      if (sel?.rangeCount && el.contains(sel.anchorNode) && el.contains(sel.focusNode)) picked.current = sel.toString();
    };
    document.addEventListener("selectionchange", changed);
    return () => document.removeEventListener("selectionchange", changed);
  }, []);
  return (
    <Sheet title="Select text" onClose={() => client.overlay({ select: null })}>
      <pre ref={pre} class="max-h-[50vh] select-text overflow-auto whitespace-pre-wrap break-words rounded-md bg-subtle p-3 font-mono text-code">{text}</pre>
      <div class="flex justify-end">
        <Button intent="primary" onClick={() => client.overlay({ select: null, copy: picked.current || text })}>Copy</Button>
      </div>
    </Sheet>
  );
}

// The core kept a tab (or a session) whose comments its agent has not got (comments.odin
// comments_close_check): the same close again, with the user's choice. A session's agent stops with
// it, so there is nobody to send them to.
function ClosingSheet({ command }: { command: NonNullable<Overlay["closing"]> }) {
  const client = useClient();
  const tab = command.type === "close_tab";
  const title = useApp((s) => tabRow(Number(command.tab_id))(s)?.title);
  const close = (comments: "send" | "drop") => {
    client.overlay({ closing: null });
    void client.run({ ...command, comments });
  };
  const cancel = () => {
    client.overlay({ closing: null });
    void client.run({ type: "comments_ask_cancel" }, { quiet: true });
  };
  return (
    <Sheet title="Unsent comments" onClose={cancel}>
      <p class="break-words text-md">{tab ? `Send the comments made on ${title || "this tab"} before closing it, or drop them?` : "This session has comments its agent has not got. Closing it drops them."}</p>
      <div class="flex flex-wrap justify-end gap-2">
        <Button onClick={cancel}>Cancel</Button>
        <Button intent="danger" onClick={() => close("drop")}>Drop and close</Button>
        {tab ? <Button intent="primary" onClick={() => close("send")}>Send and close</Button> : null}
      </div>
    </Sheet>
  );
}

export function Sheets() {
  const o = useApp((s) => s.ui.overlay);
  if (o.closing !== null) return <ClosingSheet command={o.closing} />;
  if (o.copy !== null) return <CopySheet text={o.copy} />;
  if (o.link !== null) return <LinkSheet url={o.link} />;
  if (o.select !== null) return <SelectSheet text={o.select} />;
  return null;
}
