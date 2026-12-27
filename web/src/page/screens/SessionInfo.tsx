// Session info: respects the browser handle contract (`See::file` sends `@<checkout>/...` handles
// and `See::host` omits local-only transcript `file`), never leaks opaque handles as host paths,
// copies relative path / formatted facts locally via CopySheet, renames conversation, and sends
// to Atlas with stale-navigation / unpair guards and local copy fallback.

import { useEffect, useRef, useState } from "preact/hooks";
import type { ConversationId, ConversationInfoReply } from "../../net/protocol.ts";
import { Button, Card, Empty, FIELD, Section } from "../../ui/kit.tsx";
import { useHost, usePage } from "../app/context.ts";
import { ago, May, nameOf, Press, Read } from "./look.tsx";
import { useUnsent } from "./unsent.ts";

const BROWSER_HANDLE = /^@[0-9a-f]{32}(?:\/(.*))?$/;

type FolderInfo =
  | { readonly kind: "relative"; readonly path: string }
  | { readonly kind: "host"; readonly path: string }
  | { readonly kind: "desktop_only"; readonly label?: string };

function describeFolder(folder: string): FolderInfo {
  const match = BROWSER_HANDLE.exec(folder);
  if (match) {
    const inside = match[1] ?? "";
    return inside ? { kind: "relative", path: inside } : { kind: "desktop_only" };
  }
  if (folder.startsWith("/") || folder.startsWith("~/")) {
    return { kind: "host", path: folder };
  }
  return { kind: "desktop_only", label: folder || undefined };
}

export function SessionInfo({ conversation, onBack }: { conversation: ConversationId; onBack?: () => void }) {
  const [rev, setRev] = useState(0);
  return (
    <div class="flex flex-col gap-4">
      {onBack ? (
        <div class="flex">
          <Button intent="ghost" icon="back" onClick={onBack}>Back to actions</Button>
        </div>
      ) : null}
      <May command="conversation.info">
        <Read command="conversation.info" args={{ conversation }} since={rev}>
          {(info) => <InfoBody key={`${info.conversation}:${info.title}`} info={info} onRenamed={() => setRev((n) => n + 1)} />}
        </Read>
      </May>
    </div>
  );
}

function InfoBody({ info, onRenamed }: { info: ConversationInfoReply; onRenamed: () => void }) {
  const page = usePage();
  const host = useHost();
  const [title, setTitle] = useState(info.title);
  const [busy, setBusy] = useState(false);
  const [draftNote, setDraftNote] = useState("");
  const mounted = useRef(true);
  const trimmed = title.trim();
  const isDirty = trimmed !== info.title;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    setTitle(info.title);
  }, [info.conversation, info.title]);

  useUnsent(page.core, isDirty, () => setTitle(info.title));

  const folderInfo = describeFolder(info.folder);

  const copyLocal = (text: string) => {
    if (!text) return;
    page.asks({ is: "copy", text });
  };

  const sendToAtlas = async () => {
    const still = page.stillHere();
    setDraftNote("");
    const ended = await page.run("atlas.draft", { conversation: info.conversation });
    if (!mounted.current || !still()) return;
    if (ended.end === "ok") {
      if (!ended.reply.copied) {
        page.says("Pasted into Atlas without sending.");
        return;
      }
      const why = ended.reply.why ? `Couldn't paste into Atlas (${ended.reply.why}): copy the facts here.` : "Couldn't paste into Atlas: copy the facts here.";
      setDraftNote(why);
      page.says(why, true);
      if (info.text) page.asks({ is: "copy", text: info.text });
      return;
    }
    setDraftNote("Couldn't send to Atlas: session info is still ready to copy here.");
    if (info.text) page.asks({ is: "copy", text: info.text });
  };

  const rename = async (event: Event) => {
    event.preventDefault();
    if (!trimmed || trimmed === info.title || busy) return;
    setBusy(true);
    try {
      const ended = await page.run("conversation.rename", { conversation: info.conversation, title: trimmed });
      if (ended.end === "ok" && mounted.current) onRenamed();
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  return (
    <div class="flex flex-col gap-4">
      <Card>
        <div class="flex flex-col gap-1">
          <p class="break-words text-md font-semibold">{info.title || "Untitled"}</p>
          <p class="break-words text-sm text-muted">
            {[nameOf(info.harness), info.model, info.used ? `used ${ago(info.used)}` : info.changed ? `changed ${ago(info.changed)}` : ""].filter(Boolean).join(" · ")}
          </p>
        </div>
        <dl class="flex flex-col gap-2 text-sm">
          {folderInfo.kind === "relative" ? (
            <div>
              <dt class="text-muted">Subfolder in checkout</dt>
              <dd class="break-all font-mono text-code">{folderInfo.path}</dd>
            </div>
          ) : folderInfo.kind === "host" ? (
            <div>
              <dt class="text-muted">Project folder</dt>
              <dd class="break-all font-mono text-code">{folderInfo.path}</dd>
            </div>
          ) : (
            <div>
              <dt class="text-muted">Project folder</dt>
              <dd class="text-muted">
                {folderInfo.label ? `${folderInfo.label} · ` : ""}Full folder path stays on {host}.
              </dd>
            </div>
          )}
          <div>
            <dt class="text-muted">Transcript file</dt>
            {info.file ? (
              <dd class="break-all font-mono text-code">{info.file}</dd>
            ) : (
              <dd class="text-muted">Available on {host} only.</dd>
            )}
          </div>
        </dl>
        {info.text ? <pre class="max-h-48 overflow-auto whitespace-pre-wrap break-words rounded-md bg-subtle p-2 font-mono text-code">{info.text}</pre> : null}
        {draftNote ? <p class="break-words text-sm text-warning" role="status">{draftNote}</p> : null}
        <div class="flex flex-wrap gap-2">
          {folderInfo.kind === "relative" ? <Button onClick={() => copyLocal(folderInfo.path)}>Copy relative path</Button> : null}
          {folderInfo.kind === "host" ? <Button onClick={() => copyLocal(folderInfo.path)}>Copy folder path</Button> : null}
          {info.file ? <Button onClick={() => copyLocal(info.file!)}>Copy transcript path</Button> : null}
          {info.text ? <Button onClick={() => copyLocal(info.text)}>Copy session info</Button> : null}
          <Press key={`atlas:${info.conversation}`} command="atlas.draft" intent="primary" icon="atlas" does={sendToAtlas}>
            Send to Atlas
          </Press>
        </div>
      </Card>
      <May command="conversation.rename">
        <Section title="Rename conversation">
          <form class="flex flex-wrap gap-2 px-1" onSubmit={(e) => void rename(e)}>
            <input
              class={FIELD}
              type="text"
              aria-label="Conversation title"
              placeholder="Conversation title"
              value={title}
              readOnly={busy}
              onInput={(e) => setTitle(e.currentTarget.value)}
            />
            <Button type="submit" isBusy={busy} disabled={!trimmed || trimmed === info.title}>
              Rename conversation
            </Button>
          </form>
        </Section>
      </May>
    </div>
  );
}

export function MissingInfo() {
  return <Empty>Session info is not available for this browser.</Empty>;
}
