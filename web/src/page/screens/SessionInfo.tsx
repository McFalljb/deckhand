// Session info: actual project folder and transcript path (never display name, never credentials),
// local copy via the page's CopySheet, rename conversation, and Send to Atlas with local fallback.

import { useEffect, useState } from "preact/hooks";
import type { ConversationId, ConversationInfoReply } from "../../net/protocol.ts";
import { Button, Card, Empty, FIELD, Section } from "../../ui/kit.tsx";
import { usePage } from "../app/context.ts";
import { ago, May, nameOf, Press, Read } from "./look.tsx";
import { useUnsent } from "./unsent.ts";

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
  const [title, setTitle] = useState(info.title);
  const [busy, setBusy] = useState(false);
  const [draftNote, setDraftNote] = useState("");
  const trimmed = title.trim();
  const isDirty = trimmed !== info.title;

  useEffect(() => {
    setTitle(info.title);
  }, [info.conversation, info.title]);

  useUnsent(page.core, isDirty, () => setTitle(info.title));

  const copyLocal = (text: string) => {
    if (!text) return;
    page.asks({ is: "copy", text });
  };

  const sendToAtlas = async () => {
    setDraftNote("");
    const ended = await page.run("atlas.draft", { conversation: info.conversation });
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
      if (ended.end === "ok") onRenamed();
    } finally {
      setBusy(false);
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
          {info.folder ? (
            <div>
              <dt class="text-muted">Project folder</dt>
              <dd class="break-all font-mono text-code">{info.folder}</dd>
            </div>
          ) : null}
          {info.file ? (
            <div>
              <dt class="text-muted">Transcript file</dt>
              <dd class="break-all font-mono text-code">{info.file}</dd>
            </div>
          ) : null}
        </dl>
        {info.text ? <pre class="max-h-48 overflow-auto whitespace-pre-wrap break-words rounded-md bg-subtle p-2 font-mono text-code">{info.text}</pre> : null}
        {draftNote ? <p class="break-words text-sm text-warning" role="status">{draftNote}</p> : null}
        <div class="flex flex-wrap gap-2">
          {info.folder ? <Button onClick={() => copyLocal(info.folder)}>Copy folder path</Button> : null}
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
