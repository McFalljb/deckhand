// The panels over the page, the same on a phone (up from the bottom) and a wide page (at the side).

import { useApp } from "../store/hooks.ts";
import { openSessions } from "../store/select.ts";
import type { Drawer } from "../store/types.ts";
import { shallow } from "../store/hooks.ts";
import { Button, Empty, Sheet } from "../ui/kit.tsx";
import { SessionLine } from "../views/Now.tsx";
import { NewSession } from "../views/NewSession.tsx";
import { Notices } from "../views/Notices.tsx";
import { SessionActions, TabList } from "../views/Session.tsx";
import { Settings } from "../views/Settings.tsx";
import { useClient } from "./ctx.ts";

const TITLE: Record<Exclude<Drawer, "">, string> = { sessions: "Sessions", tabs: "Tabs", settings: "Settings", notices: "Notifications", new: "New session", more: "Session" };

function Sessions() {
  const client = useClient();
  const rows = useApp((s) => openSessions(s).filter((x) => !x.home).sort((a, b) => a.sort_order.attention - b.sort_order.attention), shallow);
  const current = useApp((s) => s.desk.current_session);
  return (
    <>
      <div class="flex flex-col">{rows.length ? rows.map((r) => <SessionLine key={r.id} row={r} on={r.id === current} />) : <Empty>No session is open.</Empty>}</div>
      <div class="px-3"><Button icon="plus" onClick={() => client.drawer("new")}>New session</Button></div>
    </>
  );
}

const BODY: Record<Exclude<Drawer, "">, () => any> = { sessions: Sessions, tabs: TabList, settings: Settings, notices: Notices, new: NewSession, more: SessionActions };

export function Drawers() {
  const client = useClient();
  const d = useApp((s) => s.ui.drawer);
  if (!d) return null;
  const Body = BODY[d];
  return (
    <Sheet key={d} side title={TITLE[d]} onClose={() => client.drawer("")}>
      <Body />
    </Sheet>
  );
}
