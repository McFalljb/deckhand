// What a browser may set: how Deckhand looks, for every window, and what is this browser's alone: its terminals' letters, its
// notifications and its pairing. All else is set at the machine itself.

import type { ComponentChildren } from "preact";
import { useEffect, useReducer, useState } from "preact/hooks";
import { unpair } from "../../api.ts";
import type { Appearance, Preset, Setting, TextSize, UsageRow } from "../../net/protocol.ts";
import { currentPushEnv, disablePush, enablePush, fetchPushConfig, pushSupportState, sendTestPush, type PushSupportState } from "../../push.ts";
import { TERM_FONT_MAX, TERM_FONT_MIN } from "../../termtouch.ts";
import { THEMES } from "../../theme.gen.ts";
import { resolveTheme } from "../../theme.ts";
import { Badge, Button, Chip, Empty, Section } from "../../ui/kit.tsx";
import { byName } from "../app/browser.ts";
import { useHost, usePage, useViews } from "../app/context.ts";
import { ago, May, nameOf, Press } from "./look.tsx";

const SIZES: readonly TextSize[] = ["small", "medium", "default", "large"];
const MODES: readonly Appearance[] = ["system", "light", "dark"];
const named = (value: string) => value[0].toUpperCase() + value.slice(1);

export function Settings() {
  const page = usePage();
  return (
    <>
      <May command="setting.set"><Section title="Appearance"><Look /></Section></May>
      <Section title="This browser">
        <Letters />
        <Push />
        <Unpair />
      </Section>
      <Section title="Usage" end={<Press command="usage.refresh" intent="ghost" icon="reload" label="Read usage again" does={() => page.run("usage.refresh", {})} />}><Usage /></Section>
      <Section title="About"><About /></Section>
    </>
  );
}

function Look() {
  const page = usePage(), settings = useViews((views) => views.settings?.settings);
  if (!settings) return <Empty>The settings aren't known yet.</Empty>;
  const set = byName(settings), sets = (setting: Setting) => void page.run("setting.set", { setting }), isStill = !!set.reduce_motion;
  return (
    <div class="flex flex-col gap-3">
      <Choice title="Theme" options={Object.entries(THEMES).map(([name, { label }]) => [name, label])} value={resolveTheme(set.theme)} picks={(value) => sets({ name: "theme", value })} />
      <Choice title="Light or dark" options={MODES.map((it) => [it, named(it)])} value={set.appearance} picks={(value) => sets({ name: "appearance", value })} />
      <Choice title="Text size" options={SIZES.map((it) => [it, named(it)])} value={set.text_size} picks={(value) => sets({ name: "text_size", value })} />
      <Choice title="Reduce motion" options={[["on", "On"], ["off", "Off"]]} value={isStill ? "on" : "off"} picks={(value) => sets({ name: "reduce_motion", value: value === "on" })} />
    </div>
  );
}
function Choice<T extends string>({ title, options, value, picks }: { title: string; options: readonly (readonly [T, string])[]; value: T | undefined; picks: (value: T) => void }) {
  return (
    <div class="flex flex-col gap-1 px-3" role="group" aria-label={title}>
      <span class="text-sm text-secondary">{title}</span>
      <div class="flex flex-wrap gap-2">{options.map(([it, label]) => <Chip key={it} on={it === value} onClick={() => picks(it)}>{label}</Chip>)}</div>
    </div>
  );
}
function Line({ title, sub, children }: { title: string; sub?: ComponentChildren; children?: ComponentChildren }) {
  return (
    <div class="flex flex-wrap items-center gap-2 px-3 py-1">
      <div class="min-w-0 flex-[1_1_160px]">
        <p class="break-words text-md">{title}</p>
        {sub ? <p class="break-words text-sm text-muted">{sub}</p> : null}
      </div>
      {children}
    </div>
  );
}

// ---- this browser

function Letters() {
  const { parts } = usePage(), [, draw] = useReducer((n: number) => n + 1, 0), size = parts.fontSize();
  const sets = (px: number) => (parts.setFontSize(px), draw(0));
  return (
    <Line title="Terminal text" sub={`${size} px`}>
      <Button label="Text smaller" disabled={size <= TERM_FONT_MIN} onClick={() => sets(size - 1)}>A−</Button>
      <Button label="Text larger" disabled={size >= TERM_FONT_MAX} onClick={() => sets(size + 1)}>A+</Button>
    </Line>
  );
}

const PUSH: { readonly [S in PushSupportState]: string } = {
  ready: "Alerts on this device when an agent waits for you or hits an error.",
  insecure: "Push needs HTTPS: open Deckhand over HTTPS (for example, Tailscale Serve).",
  "ios-install-needed": "On iOS, add Deckhand to your Home Screen (Share › Add to Home Screen) and open it from there.",
  unsupported: "This browser has no Web Push.",
  denied: "Notifications are blocked for this site in the browser's settings.",
};
/** (Each is done right from the tap: a browser asks the user only then.) */
function Push() {
  const page = usePage(), [support, setSupport] = useState(() => pushSupportState(currentPushEnv())), [isOn, setOn] = useState<boolean | null>(null), [problem, setProblem] = useState("");
  const [asked, again] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    if (support !== "ready") return;
    let isOver = false;
    void (async () => {
      const config = await fetchPushConfig(), here = await navigator.serviceWorker?.getRegistration?.("/").then((it) => it?.pushManager?.getSubscription?.()).catch(() => null);
      if (isOver) return;
      setProblem(config.ok ? "" : (config.error ?? "Couldn't read whether they are on."));
      setOn(config.ok ? !!config.data?.subscribed && !!here : null);
    })();
    return () => void (isOver = true);
  }, [support, asked]);
  const tries = async (what: () => Promise<{ readonly ok: boolean; readonly error?: string; readonly denied?: boolean }>, then: () => void) => {
    setProblem("");
    const done = await what();
    if (done.ok) then();
    else if (done.denied) setSupport("denied");
    else setProblem(done.error ?? "Couldn't change the notifications. Try again.");
  };
  const change = isOn ? disablePush : enablePush;
  return (
    <Line title="Notifications" sub={<span aria-live="polite" class={problem ? "text-danger" : ""}>{problem || PUSH[support]}</span>}>
      {support !== "ready" ? null : problem && isOn === null ? <Button onClick={() => again(0)}>Retry</Button> : (
        <>
          {isOn ? <Press does={() => tries(sendTestPush, () => page.says("Test notification sent"))}>Test</Press> : null}
          <Press key={String(isOn)} intent={isOn ? "plain" : "primary"} disabled={isOn === null} does={() => tries(change, () => setOn(!isOn))}>{isOn ? "Turn off" : "Turn on"}</Press>
        </>
      )}
    </Line>
  );
}

/** The page forgets the pairing only once the core has let it go. */
function Unpair() {
  const page = usePage(), [isAsked, asks] = useState(false);
  const does = async () => {
    if (await unpair()) page.core.unpaired();
    else page.says("Could not unpair this browser: check the connection and try again", true);
  };
  return (
    <Line title={isAsked ? "Unpair this browser?" : "Pairing"} sub="Unpairing removes this browser's access and notifications, and what you typed here and haven't sent. You need a new code to come back.">
      {isAsked ? <><Button onClick={() => asks(false)}>Cancel</Button><Press intent="danger" does={does}>Unpair</Press></> : <Button key="asks" intent="danger" onClick={() => asks(true)}>Unpair…</Button>}
    </Line>
  );
}

// ---- only to be read

const READS: { readonly [K in UsageRow["state"]["kind"]]: string } = { not_read: "Not read yet", read: "", signed_out: "Signed out", no_limits: "No limits of a plan" };
function Usage() {
  const rows = useViews((views) => views.usage?.rows), now = Date.now();
  if (!rows?.length) return <Empty>{rows ? "No account is used here." : "Nothing is known of it yet."}</Empty>;
  return (
    <>
      {rows.map(({ harness, account, provider, plan, state, limit_reached, limits, problem, at }) => (
        <div key={[harness, account, provider].join(" ")} class="flex flex-col gap-1 px-3 py-1">
          <p class="flex flex-wrap items-center gap-2 text-md"><span class="truncate">{[nameOf(harness), account, provider].filter(Boolean).join(" · ")}</span>{plan ? <Badge>{plan}</Badge> : null}{limit_reached ? <Badge tone="danger">Limit reached</Badge> : null}</p>
          {problem || READS[state.kind] ? <p class={`break-words text-sm ${problem ? "text-danger" : "text-muted"}`}>{problem ? [problem, at && `last read ${ago(at)}`].filter(Boolean).join(" · ") : READS[state.kind]}</p> : null}
          {limits?.map(({ name, percent, resets }) => {
            // (once it has begun anew nobody knows how much is used, until it is read again)
            const used = resets !== undefined && resets <= now && (at ?? 0) < resets ? undefined : percent;
            return (
              <div key={name} class="flex items-center gap-2 text-sm text-muted">
                <span class="w-24 truncate">{name}</span>
                {used === undefined ? <span class="flex-1">Not known</span> : <><meter class="h-2 flex-1" min={0} max={100} high={90} value={used} aria-label={`${name} used`} /><span class="w-10 text-right">{Math.round(used)}%</span></>}
              </div>
            );
          })}
        </div>
      ))}
    </>
  );
}

const CAREFUL: { readonly [P in Preset]: string } = { strict: "Strict", balanced: "Balanced", free: "Free", custom: "Custom" };
function About() {
  const host = useHost(), status = useViews((views) => views.status), policy = useViews((views) => views.settings?.policy), next = status?.update.version;
  const may = policy && `What agents may do: ${CAREFUL[policy.names.tab_agent ?? policy.level]}, set on ${host} only`;
  return <Line title={host} sub={[status && `Deckhand ${status.version}`, may].filter(Boolean).join(" · ")}>{next && next !== status.version ? <Badge tone="info">{next} is out</Badge> : null}</Line>;
}
