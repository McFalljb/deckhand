// The bell: what finished, waits or failed, the newest first. A tap goes there.

import { can } from "../../net/core.ts";
import type { NoticeKind, NoticeRow } from "../../net/protocol.ts";
import { Empty, Row } from "../../ui/kit.tsx";
import { usePage, useViews } from "../app/context.ts";
import type { Page } from "../store/page.ts";
import { spaceName, spaceOf } from "../store/select.ts";
import { ago, Press } from "./look.tsx";

const DOTS: { readonly [K in NoticeKind]: string } = { waiting: "bg-warning", error: "bg-danger", exited: "bg-danger", finished: "bg-success", job: "bg-info", service: "bg-info", plugin: "bg-info", agent: "bg-info" };

function follows(page: Page, { notice, read, session, tab, conversation }: NoticeRow): void {
  const shown = page.core.shown.getState(), { sessions, tabs, history } = shown.views;
  page.opens(null);
  if (!read && can(shown, "notice.mark_read")) void page.run("notice.mark_read", { which: { notice } });
  if (session && sessions?.[session]) page.toSession(session, tab && tabs?.[tab] ? tab : null);
  else if (conversation && history?.[conversation] && can(shown, "session.open")) void page.resumes(conversation);
}
export function Notices() {
  const page = usePage(), unread = useViews((views) => views.notifications?.unread ?? 0);
  const rows = useViews((views) => [...(views.notifications?.rows ?? [])].sort((a, b) => b.at - a.at));
  if (!rows.length) return <Empty>No notifications.</Empty>;
  return (
    <>
      <div class="flex flex-wrap gap-2 px-3">
        <Press command="notice.mark_read" disabled={!unread} does={() => page.run("notice.mark_read", { which: { all: true } })}>Mark all as read</Press>
        <Press command="notice.clear" does={() => page.run("notice.clear", {})}>Clear</Press>
      </div>
      <div class="flex flex-col">{rows.map((it) => <Notice key={it.notice} row={it} />)}</div>
    </>
  );
}
function Notice({ row }: { row: NoticeRow }) {
  const page = usePage(), place = useViews((views) => (row.project || row.session ? spaceName(views, spaceOf(row)) : ""));
  return (
    <Row
      lead={<span class={`size-2 shrink-0 rounded-full ${row.read ? "" : DOTS[row.kind]}`} role={row.read ? undefined : "img"} aria-label={row.read ? undefined : "Not read"} />}
      title={row.title}
      sub={[place, row.summary].filter(Boolean).join(" · ")}
      end={<span class="text-sm text-muted">{ago(row.at)}</span>}
      onClick={() => follows(page, row)}
    />
  );
}
