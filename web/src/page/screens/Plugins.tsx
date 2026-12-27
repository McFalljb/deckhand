// Only what the core says about a plugin and what it shows outside its own pane. Never run a different package.

import type { PluginCall, PluginRow } from "../../net/protocol.ts";
import { Badge, Card, Empty } from "../../ui/kit.tsx";
import { usePage, usePlace, useViews } from "../app/context.ts";
import { keyOf } from "../store/page.ts";
import { activePlugins, machineIn, rowsOf } from "../store/select.ts";
import { useMayEver } from "../use.ts";
import { Press, Read, Run, TONES } from "./look.tsx";

const sameMachineSession = (plugin: string, session: string | undefined) =>
  session && machineIn(plugin) === machineIn(session) ? session : undefined;

function Action({ about, action, title }: { about: PluginRow; action?: string; title: string }) {
  const page = usePage(), session = sameMachineSession(about.plugin, usePlace()?.session), { plugin, package: hash } = about;
  const call: PluginCall | Pick<PluginCall, "plugin" | "package"> = { plugin, package: hash, ...(action !== undefined && { action, ...(session ? { session } : {}) }) };
  return <Press key={keyOf(["plugin", call])} command={action !== undefined ? "plugin.action" : "plugin.disable"} class="max-w-full break-words" does={() => page.plugin(call)}>{title}</Press>;
}

export function Bars() {
  const plugins = useViews(activePlugins), session = usePlace()?.session, may = useMayEver(usePage().core, "plugin.action");
  const bars = plugins.flatMap(({ about, shown }) =>
    shown.bars
      .filter(({ on }) => ("all" in on ? machineIn(about.plugin) === (session ? machineIn(session) : null) : on.session === session))
      .map((it) => (
        <div key={`${about.plugin} ${it.id}`} class="flex flex-wrap items-center gap-2 px-2 py-1 text-md">
          <Badge tone={TONES[it.tone ?? "neutral"]}>{about.name}</Badge>
          {it.action && may ? <Action about={about} action={it.action} title={it.text} /> : <span class="break-words">{it.text}</span>}
        </div>
      )),
  );
  return bars.length ? <div class="max-h-[25vh] shrink-0 overflow-y-auto border-b border-default bg-panel">{bars}</div> : null;
}

export function Plugins() {
  const settings = useViews((v) => v.settings), plugins = useViews((v) => v.plugins), active = useViews(activePlugins), may = useMayEver(usePage().core, "plugin.list");
  const paused = settings?.plugins_paused;
  const list = (rows: PluginRow[]) => rows.length ? rows.map((about) => {
    const it = active.find((it) => it.about === about);
    const canDisable = machineIn(about.plugin) === null && about.state !== "disabled";
    return <Card key={about.plugin}>
      <p class="break-words text-md">{about.name} · {about.version} · {about.state.replaceAll("_", " ")}</p>
      {about.last_error && <p class="break-words text-danger">{about.last_error}</p>}
      {(it || canDisable) && <div class="flex flex-wrap gap-2">
        {it?.shown.actions.map((a) => <Action key={a.id} about={about} action={a.id} title={a.title} />)}
        {canDisable && <Action about={about} title="Turn off" />}
      </div>}
    </Card>;
  }) : <Empty>No plugins.</Empty>;
  return <>
    <p class="px-3 text-sm text-muted">Answer plugin questions and review new packages at your Mac.</p>
    {settings?.plugins_on ? (
      paused
        ? <p class="px-3 text-sm text-warning">Plugins are paused. Resume them at your Mac.</p>
        : <Run command="plugin.pause_all" args={{ paused: true }}>Pause plugins</Run>
    ) : null}
    {plugins ? list(rowsOf(plugins).map((it) => it.about)) : may ? <Read command="plugin.list" args={{}}>{({ plugins }) => list(plugins)}</Read> : <Empty>Plugins are not available yet.</Empty>}
  </>;
}
