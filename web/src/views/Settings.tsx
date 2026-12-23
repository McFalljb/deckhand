// Settings a browser may change: how Deckhand looks (shared with the Mac's window) and what is this
// browser's alone (its terminals' text, its notifications, its pairing). Everything else in
// Settings is the Mac's.

import { useEffect, useReducer, useState } from "preact/hooks";
import { unpair } from "../api.ts";
import { useClient } from "../app/ctx.ts";
import { setTermFont, termFontSize } from "../app/Term.tsx";
import { currentPushEnv, disablePush, enablePush, fetchPushConfig, pushSupportState, sendTestPush, type PushSupportState } from "../push.ts";
import { useApp } from "../store/hooks.ts";
import { TERM_FONT_MAX, TERM_FONT_MIN } from "../termtouch.ts";
import { THEMES } from "../theme.gen.ts";
import { resolveTheme } from "../theme.ts";
import { Badge, Button, Chip, Section } from "../ui/kit.tsx";
import type { ComponentChildren } from "preact";

const SIZES = ["small", "medium", "default", "large"];
const MODES = ["system", "light", "dark"];
const cap = (s: string) => s[0].toUpperCase() + s.slice(1);

function Choice(props: { title: string; options: [string, string][]; value: string; onPick: (v: string) => void }) {
  return (
    <div class="flex flex-col gap-1 px-3" role="group" aria-label={props.title}>
      <span class="text-sm text-secondary">{props.title}</span>
      <div class="flex flex-wrap gap-2">{props.options.map(([v, label]) => <Chip key={v} on={v === props.value} onClick={() => props.onPick(v)}>{label}</Chip>)}</div>
    </div>
  );
}

export function Line({ title, sub, children }: { title: string; sub?: ComponentChildren; children?: ComponentChildren }) {
  return (
    <div class="flex items-center gap-2 px-3 py-1">
      <div class="min-w-0 flex-1">
        <p class="text-md">{title}</p>
        {sub ? <p class="text-sm text-muted">{sub}</p> : null}
      </div>
      {children}
    </div>
  );
}

export function Settings() {
  const client = useClient();
  const s = useApp((x) => x.settings);
  const host = useApp((x) => x.connection.host || "the Mac");
  return (
    <>
      <Section title="Appearance">
        <div class="flex flex-col gap-3">
          <Choice title="Theme" value={resolveTheme(s.theme)} options={Object.entries(THEMES).map(([k, t]) => [k, t.label])} onPick={(name) => void client.run({ type: "set_theme", name })} />
          <Choice title="Light or dark" value={s.appearance ?? "system"} options={MODES.map((m) => [m, cap(m)])} onPick={(mode) => void client.run({ type: "set_appearance", mode })} />
          <Choice title="Text size" value={s.text_size ?? "default"} options={SIZES.map((m) => [m, cap(m)])} onPick={(size) => void client.run({ type: "set_text_size", size })} />
          <Line title="Reduce motion">
            <Chip on={!!s.reduce_motion} onClick={() => void client.run({ type: "set_reduce_motion", on: !s.reduce_motion })}>{s.reduce_motion ? "On" : "Off"}</Chip>
          </Line>
        </div>
      </Section>
      <Section title="This browser">
        <TermText />
        <Push />
        <Unpair />
      </Section>
      <UsageSection />
      <Section title="About">
        <Line title={host} sub={[s.updates?.current && `Deckhand ${s.updates.current}`, s.safety?.permission_summary].filter(Boolean).join(" · ")}>
          {s.updates?.latest && s.updates.latest !== s.updates.current ? <Badge tone="info">{s.updates.latest} is out</Badge> : null}
        </Line>
      </Section>
    </>
  );
}

function UsageSection() {
  const client = useClient();
  const items = useApp((s) => s.usage.items) ?? [];
  if (!items.length) return null;
  return (
    <Section title="Usage" end={<Button intent="ghost" icon="reload" label="Read usage again" busy="refresh_usage" onClick={() => void client.run({ type: "refresh_usage" })} />}>
      {items.map((u, i) => (
        <div key={i} class="flex flex-col gap-1 px-3 py-1">
          <p class="flex items-center gap-2 text-md"><span class="truncate">{u.label || u.source}</span>{u.plan ? <Badge>{u.plan}</Badge> : null}{u.limit_hit ? <Badge tone="danger">Limit reached</Badge> : null}</p>
          {u.bars?.filter((b) => b.known !== false).map((b) => (
            <div key={b.name} class="flex items-center gap-2 text-sm text-muted">
              <span class="w-24 truncate">{b.label || b.name}</span>
              <meter class="h-2 flex-1" min={0} max={100} high={90} value={b.used} aria-label={`${b.label || b.name} used`} />
              <span class="w-10 text-right">{Math.round(b.used)}%</span>
            </div>
          ))}
        </div>
      ))}
    </Section>
  );
}

function TermText() {
  const [, tick] = useReducer((x: number) => x + 1, 0);
  const size = termFontSize();
  const step = (d: number) => {
    setTermFont(size + d);
    tick(0);
  };
  return (
    <Line title="Terminal text" sub={`${size} px`}>
      <Button label="Text smaller" disabled={size <= TERM_FONT_MIN} onClick={() => step(-1)}>A−</Button>
      <Button label="Text larger" disabled={size >= TERM_FONT_MAX} onClick={() => step(1)}>A+</Button>
    </Line>
  );
}

const PUSH_HINT: Record<PushSupportState, string> = {
  ready: "Alerts on this device when an agent waits for you or hits an error.",
  insecure: "Push needs HTTPS: open Deckhand over HTTPS (for example, Tailscale Serve).",
  "ios-install-needed": "On iOS, add Deckhand to your Home Screen (Share › Add to Home Screen) and open it from there.",
  unsupported: "This browser has no Web Push.",
  denied: "Notifications are blocked for this site in the browser's settings.",
};

// Each runs from the user's tap (the browser asks for permission only then).
function Push() {
  const client = useClient();
  const [support, setSupport] = useState<PushSupportState>(() => pushSupportState(currentPushEnv()));
  const [on, setOn] = useState<boolean | null>(null); // null: still reading
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [attempt, retry] = useReducer((x: number) => x + 1, 0);
  useEffect(() => {
    if (support !== "ready") return;
    setErr("");
    let live = true;
    void (async () => {
      const cfg = await fetchPushConfig();
      if (!live) return;
      if (!cfg.ok) return setErr(cfg.error ?? "Could not read the push setup");
      const sub = await navigator.serviceWorker?.getRegistration?.("/").then((r) => r?.pushManager?.getSubscription?.()).catch(() => null);
      if (live) setOn(!!cfg.data?.subscribed && !!sub);
    })();
    return () => {
      live = false;
    };
  }, [attempt, support]);
  const act = async (what: "toggle" | "test") => {
    setBusy(true);
    setErr("");
    const r = what === "test" ? await sendTestPush() : on ? await disablePush() : await enablePush();
    setBusy(false);
    if (!r.ok) {
      if (r.denied) setSupport("denied");
      else setErr(r.error ?? "Could not update notifications. Try again.");
    } else if (what === "test") client.toast("Test notification sent");
    else setOn(!on);
  };
  return (
    <Line title="Notifications" sub={<span aria-live="polite" class={err ? "text-danger" : ""}>{err || PUSH_HINT[support]}</span>}>
      {support !== "ready" ? null : err && on === null ? <Button onClick={() => retry(0)}>Retry</Button> : (
        <>
          {on ? <Button disabled={busy} onClick={() => void act("test")}>Test</Button> : null}
          <Button intent={on ? "plain" : "primary"} disabled={busy || on === null} onClick={() => void act("toggle")}>{on ? "Turn off" : "Turn on"}</Button>
        </>
      )}
    </Line>
  );
}

// The page reloads (to pairing) only once the server let go; a failure leaves it paired and says so.
export async function unpairBrowser(d: { unpair: () => Promise<boolean>; toast: (text: string, err: boolean) => void; reload: () => void }): Promise<boolean> {
  const ok = await d.unpair();
  if (ok) d.reload();
  else d.toast("Could not unpair this browser: check the connection and try again", true);
  return ok;
}

function Unpair() {
  const client = useClient();
  const [ask, setAsk] = useState(false);
  const [busy, setBusy] = useState(false);
  const go = async () => {
    setBusy(true);
    const reload = () => {
      location.hash = "";
      location.reload();
    };
    if (!(await unpairBrowser({ unpair, toast: (t, e) => client.toast(t, e), reload }))) setBusy(false);
  };
  return (
    <Line title={ask ? "Unpair this browser?" : "Pairing"} sub="Unpairing removes this browser's access and notifications. You need a new code to come back.">
      {ask ? <Button disabled={busy} onClick={() => setAsk(false)}>Cancel</Button> : null}
      <Button intent="danger" disabled={busy} onClick={() => (ask ? void go() : setAsk(true))}>{ask ? "Unpair" : "Unpair…"}</Button>
    </Line>
  );
}
