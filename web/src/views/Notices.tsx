// The bell: what finished, waits or failed, newest first; a tap goes there.

import { useClient } from "../app/ctx.ts";
import { useApp } from "../store/hooks.ts";
import type { NoticeRow } from "../store/types.ts";
import { ago, Button, Empty, Row } from "../ui/kit.tsx";

const DOT: Record<string, string> = { waiting: "bg-warning", error: "bg-danger", finished: "bg-success", exited: "bg-danger", job: "bg-info" };

export function Notices() {
  const client = useClient();
  const items = useApp((s) => s.notifications.items) ?? [];
  const unread = useApp((s) => s.notifications.unread ?? 0);
  const go = (n: NoticeRow) => {
    if (!n.read) void client.run({ type: "notifications_mark_read", id: n.id }, { quiet: true });
    if (n.job) return client.job(n.job);
    if (n.session && client.state.sessions.open?.some((x) => x.id === n.session)) {
      if (n.tab && client.state.tabs.items?.some((t) => t.id === n.tab)) client.focusTab(n.tab, n.session);
      else client.focusSession(n.session);
    }
  };
  if (!items.length) return <Empty>No notifications.</Empty>;
  return (
    <>
      <div class="flex gap-2 px-3">
        <Button disabled={!unread} busy="notifications_mark_read" onClick={() => void client.run({ type: "notifications_mark_read", all: true })}>Mark all as read</Button>
        <Button busy="notifications_clear" onClick={() => void client.run({ type: "notifications_clear" })}>Clear</Button>
      </div>
      <div class="flex flex-col">
        {items.map((n) => (
          <Row
            key={n.id}
            lead={<span class={`size-2 shrink-0 rounded-full ${n.read ? "bg-transparent" : DOT[n.kind] ?? "bg-info"}`} role={n.read ? undefined : "img"} aria-label={n.read ? undefined : "Not read"} />}
            title={n.title}
            sub={n.place}
            end={<span class="text-sm text-muted">{ago(n.at)}</span>}
            onClick={() => go(n)}
          />
        ))}
      </div>
    </>
  );
}
