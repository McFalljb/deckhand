// The bell: what finished, waits or failed, the newest first. A tap goes there.

import type { NoticeKind, NoticeRow } from "../../net/protocol.ts";
import { Empty, Row } from "../../ui/kit.tsx";
import { usePage, useShown, useViews } from "../app/context.ts";
import { goesBy, type Page } from "../store/page.ts";
import { jobsHere, spaceName, spaceOf } from "../store/select.ts";
import { ago, Press } from "./look.tsx";

const DOTS: { readonly [K in NoticeKind]: string } = { waiting: "bg-warning", error: "bg-danger", exited: "bg-danger", finished: "bg-success", job: "bg-info", service: "bg-info", plugin: "bg-info", agent: "bg-info" };

/** What a tap on one does, as far as this browser may: it is read, and what it is about is shown. */
function steps(page: Page, { notice, read, session, tab, conversation, job }: NoticeRow): (() => void)[] {
  const { core } = page, { views } = core.shown.getState(), { sessions, tabs, history } = views, all: (() => void)[] = [], known = tab && tabs?.[tab] ? tab : null;
  if (!read && core.can("notice.mark_read")) all.push(() => void page.run("notice.mark_read", { which: { notice } }));
  if (jobsHere(views).some((it) => it.job === job)) all.push(() => page.toPage("jobs", null, job));
  else if (session && sessions?.[session]) {
    if (core.can(goesBy(known))) all.push(() => page.toSession(session, known));
  } else if (conversation && history?.[conversation] && core.can("session.open")) all.push(() => void page.resumes(conversation));
  return all;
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
  const page = usePage(), place = useViews((views) => (row.project || row.session ? spaceName(views, spaceOf(row)) : "")), leads = useShown(() => steps(page, row).length > 0);
  return (
    <Row
      lead={<span class={`size-2 shrink-0 rounded-full ${row.read ? "" : DOTS[row.kind]}`} role={row.read ? undefined : "img"} aria-label={row.read ? undefined : "Not read"} />}
      title={row.title}
      sub={[place, row.summary].filter(Boolean).join(" · ")}
      end={<span class="text-sm text-muted">{ago(row.at)}</span>}
      onClick={leads ? () => (page.opens(null), steps(page, row).forEach((step) => step())) : undefined}
    />
  );
}
