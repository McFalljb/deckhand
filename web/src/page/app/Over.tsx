// What stands over the page whatever it shows: drawers, sheets, short messages, and texts that lost their place.

import type { JSX } from "preact";
import { useEffect, useRef } from "preact/hooks";
import type { DocRow, TabId } from "../../net/protocol.ts";
import { Button, cx, Empty, FIELD, Sheet as Panel, TAP } from "../../ui/kit.tsx";
import { Response } from "../screens/Agent.tsx";
import { Files } from "../screens/Files.tsx";
import { Plugins } from "../screens/Plugins.tsx";
import { Services } from "../screens/Services.tsx";
import { SessionLine } from "../screens/look.tsx";
import { NewButton, NewSession } from "../screens/NewSession.tsx";
import { Notices } from "../screens/Notices.tsx";
import { SessionActions, TabList } from "../screens/Session.tsx";
import { Settings } from "../screens/Settings.tsx";
import type { Asks } from "../store/closing.ts";
import { change, kept } from "../store/drafts.ts";
import type { Drawer } from "../store/page.ts";
import { sessions } from "../store/select.ts";
import { useStore } from "../use.ts";
import { named } from "../words.ts";
import { usePage, usePlace, useUi, useViews } from "./context.ts";

// ---- drawers

function Sessions() {
  const rows = useViews(sessions), place = usePlace();
  return (
    <>
      <div class="flex flex-col">{rows.length ? rows.map((it) => <SessionLine key={it.session} row={it} isOn={it.session === place?.session} />) : <Empty>No session is open.</Empty>}</div>
      <div class="px-3"><NewButton>New session</NewButton></div>
    </>
  );
}
const DRAWERS: { readonly [D in Drawer]: readonly [string, () => JSX.Element | null] } = {
  plugins: ["Plugins", Plugins], services: ["Services", Services],
  sessions: ["Sessions", Sessions], tabs: ["Tabs", TabList], notices: ["Notifications", Notices], session: ["Session", SessionActions], new: ["New session", NewSession], settings: ["Settings", Settings], files: ["Files", Files],
};
export function Drawers() {
  const page = usePage(), drawer = useUi((it) => it.drawer), isPhone = useUi((it) => it.isPhone);
  if (!drawer) return null;
  const [title, Body] = DRAWERS[drawer];
  return <Panel key={isPhone ? "compact" : drawer} side isPhone={isPhone} title={title} onClose={() => page.opens(null)}><Body /></Panel>;
}

// ---- sheets

export function Sheets() {
  const sheet = useUi((it) => it.sheet), page = usePage(), isPhone = useUi((it) => it.isPhone);
  switch (sheet?.is) {
    case "read": return <Panel title="Read" isPhone={isPhone} onClose={() => page.asks(null)}><Response key={sheet.agent} agent={sheet.agent} /></Panel>;
    case "closing": return sheet.asks.about.is === "comments" ? <Comments asks={sheet.asks} /> : <UnsavedTexts asks={sheet.asks} docs={sheet.asks.about.docs} />;
    case "copy": return <CopySheet text={sheet.text} />;
    case "link": return <LinkSheet url={sheet.url} />;
    case "select": return <SelectSheet text={sheet.text} />;
    default: return null;
  }
}
function OneSheet({ title, buttons, children }: { title: string; buttons: JSX.Element; children: JSX.Element | JSX.Element[] }) {
  const page = usePage(), isPhone = useUi((it) => it.isPhone);
  return (
    <Panel title={title} isPhone={isPhone} onClose={() => page.asks(null)}>
      {children}
      <div class="flex flex-wrap justify-end gap-2">{buttons}</div>
    </Panel>
  );
}

/** With a session its agent ends, so there is nobody who could still be sent anything. */
function Comments({ asks }: { asks: Asks }) {
  const page = usePage(), tab: TabId | null = "tab" in asks.closes ? asks.closes.tab : null, title = useViews((views) => views.tabs?.[tab!]?.title);
  const closes = (comments: "send" | "drop") => void page.closes(asks.closes, { ...asks.decided, comments });
  return (
    <OneSheet title="Unsent comments" buttons={<>
      <Button onClick={() => page.asks(null)}>Cancel</Button>
      <Button intent="danger" onClick={() => closes("drop")}>Drop and close</Button>
      {tab ? <Button intent="primary" onClick={() => closes("send")}>Send and close</Button> : null}
    </>}>
      <p class="break-words text-md">{tab ? `Send the comments made on ${title || "this tab"} before it closes, or drop them?` : "This session has comments that its agent hasn't got. They are dropped if it closes."}</p>
    </OneSheet>
  );
}
function UnsavedTexts({ asks, docs }: { asks: Asks; docs: readonly DocRow[] }) {
  const page = usePage(), closes = (then: "save" | "discard") => void page.closes(asks.closes, { ...asks.decided, unsaved: docs.map(({ doc, rev }) => ({ doc, rev, then })) });
  return (
    <OneSheet title="Unsaved changes" buttons={<>
      <Button onClick={() => page.asks(null)}>Cancel</Button>
      <Button intent="danger" onClick={() => closes("discard")}>Discard and close</Button>
      <Button intent="primary" onClick={() => closes("save")}>Save and close</Button>
    </>}>
      <p class="text-md">Not saved yet:</p>
      <ul class="list-disc break-words pl-6 text-md">{docs.map((it) => <li key={it.doc}>{named(it.path)}</li>)}</ul>
    </OneSheet>
  );
}

/** Only what a browser opens as a page. */
export function safeUrl(url: string): string | null {
  const it = URL.canParse(url) ? new URL(url) : null;
  return it && ["http:", "https:"].includes(it.protocol) ? it.href : null;
}
/** A program wrote it, so the user sees all of it before it opens. */
function LinkSheet({ url }: { url: string }) {
  const page = usePage(), safe = safeUrl(url);
  return (
    <OneSheet title="Open this link?" buttons={<>
      <Button onClick={() => page.asks({ is: "copy", text: url })}>Copy</Button>
      {safe ? <a class={cx(TAP, "inline-flex items-center justify-center rounded-md bg-accent-primary px-4 font-semibold text-on-accent")} href={safe} target="_blank" rel="noopener noreferrer" onClick={() => page.asks(null)}>Open</a> : null}
    </>}>
      <p class="break-all rounded-md bg-subtle p-3 font-mono text-code">{url}</p>
    </OneSheet>
  );
}
/** A page over plain HTTP has no clipboard: then the text is selected and copied as by hand. */
function CopySheet({ text }: { text: string }) {
  const page = usePage(), area = useRef<HTMLTextAreaElement>(null);
  const copies = async () => {
    area.current?.select();
    const isDone = navigator.clipboard && window.isSecureContext ? await navigator.clipboard.writeText(text).then(() => true, () => false) : document.execCommand("copy");
    page.says(isDone ? "Copied" : "Select the text and copy it by hand", !isDone);
    if (isDone) page.asks(null);
  };
  return (
    <OneSheet title="Copy" buttons={<Button intent="primary" onClick={() => void copies()}>Copy</Button>}>
      <textarea ref={area} class={cx(FIELD, "font-mono")} readOnly value={text} rows={6} aria-label="Text to copy" />
    </OneSheet>
  );
}
/** A finger scrolls a terminal and can't select in it. (The tap on Copy may end the selection, so it is kept as it changes.) */
function SelectSheet({ text }: { text: string }) {
  const page = usePage(), box = useRef<HTMLPreElement>(null), picked = useRef("");
  useEffect(() => {
    const it = box.current!;
    it.scrollTop = it.scrollHeight;
    const changed = () => {
      const now = document.getSelection();
      if (now?.rangeCount && it.contains(now.anchorNode) && it.contains(now.focusNode)) picked.current = now.toString();
    };
    document.addEventListener("selectionchange", changed);
    return () => document.removeEventListener("selectionchange", changed);
  }, []);
  return (
    <OneSheet title="Select text" buttons={<Button intent="primary" onClick={() => page.asks({ is: "copy", text: picked.current || text })}>Copy</Button>}>
      <pre ref={box} class="max-h-[50vh] select-text overflow-auto whitespace-pre-wrap break-words rounded-md bg-subtle p-3 font-mono text-code">{text}</pre>
    </OneSheet>
  );
}

// ---- messages

export function Toasts() {
  const toasts = useUi((it) => it.toasts);
  return (
    <div class="pointer-events-none fixed inset-x-3 bottom-[calc(var(--safe-bottom)+72px)] z-50 flex flex-col items-center gap-2" role="status" aria-live="polite">
      {toasts.map((it) => <div key={it.id} class={cx("max-w-md animate-rise break-words rounded-md border bg-elevated px-3 py-2 text-md shadow-medium", it.isBad ? "border-strong text-danger" : "border-default text-primary")}>{it.text}</div>)}
    </div>
  );
}
/** What was typed for a question or an agent that isn't there any more. (`Unsent` has the documents'.) */
export function Kept() {
  const { drafts } = usePage(), all = useStore(drafts, (it) => it), keys = useViews((views) => kept(all, views));
  return (
    <>
      {keys.map((key) => {
        const { title, text, chosen, mayBeSent } = all.get(key)!;
        return <div key={key} role="alertdialog" aria-label={`Unsent text for ${title}`} class="flex flex-col gap-2 border-b border-default p-3">
          <p class="break-words text-md">Nobody waits for this answer any more, {mayBeSent ? "and it isn't known whether this was sent" : "so it wasn't sent"}: {title}</p>
          <textarea class={cx(FIELD, "font-mono")} readOnly rows={2} aria-label={`Your text for ${title}`} value={[...chosen.map((it) => it.label), text].filter(Boolean).join("\n")} />
          <div><Button onClick={() => change(drafts, key, null)}>I don't need it</Button></div>
        </div>;
      })}
    </>
  );
}
