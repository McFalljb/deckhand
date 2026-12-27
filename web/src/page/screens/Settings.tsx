// What a browser may set: how Deckhand looks, this browser's own settings, and Harnesses/Maintenance
// (rescan sessions, refresh shell env, reload agents, rename/remove accounts, machine fleet status).
// Mac-only actions (folder choosers, add account, set default, control tokens) stay on the Mac.

import type { ComponentChildren } from "preact";
import { useEffect, useReducer, useState } from "preact/hooks";
import { unpair } from "../../api.ts";
import type { AccountRow, Appearance, HarnessId, HarnessOffer, MachineRow, MachineState, SessionId, Setting, TextSize, UsageRow } from "../../net/protocol.ts";
import { currentPushEnv, disablePush, enablePush, fetchPushConfig, pushSupportState, sendTestPush, type PushSupportState } from "../../push.ts";
import { TERM_FONT_MAX, TERM_FONT_MIN } from "../../termtouch.ts";
import { THEMES } from "../../theme.gen.ts";
import { Badge, Button, Card, Chip, Empty, FIELD, Section } from "../../ui/kit.tsx";
import { byName } from "../app/browser.ts";
import { useHost, usePage, useShown, useViews } from "../app/context.ts";
import { machineIn, rowsOf, sessions } from "../store/select.ts";
import { useMayEver } from "../use.ts";
import { ago, May, nameOf, Press } from "./look.tsx";
import { useUnsent } from "./unsent.ts";

const SIZES: readonly TextSize[] = ["small", "medium", "default", "large"];
export const MODES: readonly Appearance[] = ["light", "dark", "system"];
export const LOOKS = Object.entries(THEMES).map(([name, { label }]) => [name, label] as const);
const named = (value: string) => value[0].toUpperCase() + value.slice(1);

export function Settings() {
  const page = usePage();
  const [part, setPart] = useState<"General" | "Harnesses">("General");
  const mayHarnesses =
    useMayEver(page.core, "project.rescan") ||
    useMayEver(page.core, "setup.refresh_shell_env") ||
    useMayEver(page.core, "agent.reload") ||
    useMayEver(page.core, "agent.reload_later") ||
    useMayEver(page.core, "agent.restart") ||
    useMayEver(page.core, "agent.account.rename") ||
    useMayEver(page.core, "agent.account.remove") ||
    useMayEver(page.core, "machine.connect");

  const shown = part === "Harnesses" && mayHarnesses ? "Harnesses" : "General";

  return (
    <>
      {mayHarnesses ? (
        <div class="flex flex-wrap gap-2 px-3" role="group" aria-label="Settings sections">
          <Chip on={shown === "General"} onClick={() => setPart("General")}>General</Chip>
          <Chip on={shown === "Harnesses"} onClick={() => setPart("Harnesses")}>Harnesses</Chip>
        </div>
      ) : null}
      {shown === "Harnesses" ? (
        <HarnessesPanel />
      ) : (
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
      )}
    </>
  );
}

// ---- harnesses, maintenance, accounts, fleet

const OFFER_WORDS: { readonly [K in HarnessOffer["offer"]]: string } = {
  files: "instruction files changed",
  version: "new version available",
  integration: "integration updated",
  extensions: "extensions changed",
  tools: "tools changed",
};

const MACHINE_STATES: { readonly [S in MachineState]: string } = {
  here: "This machine",
  online: "Online",
  connecting: "Connecting…",
  reconnecting: "Reconnecting…",
  stale: "Not answering",
  offline: "Offline",
  updating: "Updating…",
  needs_login: "Needs a login",
  needs_update: "Needs an update",
  not_installed: "Deckhand isn't installed",
  refused: "Lets nobody in",
  unsupported: "Not supported",
};

const RECONNECTS: readonly MachineState[] = ["stale", "offline", "refused"];

function HarnessesPanel() {
  const page = usePage();
  const host = useHost();
  const status = useViews((views) => views.status);
  const accounts = useViews((views) => views.settings?.accounts);
  const machines = useViews((views) => views.workspaces?.machines ?? []);
  const openSessions = useViews(sessions);
  const activeHarnesses = useViews((views) => {
    const set = new Set<HarnessId>();
    for (const a of rowsOf(views.agents)) set.add(a.harness);
    for (const s of views.start?.everywhere ?? []) if (s.state === "ready") set.add(s.harness);
    return [...set];
  });

  const reloadResult = (reply: { now: readonly string[]; once_idle: readonly string[]; cant: readonly string[] }) => {
    if (reply.cant.length) page.says(`Couldn't reload ${reply.cant.length} agent(s).`, true);
    else if (reply.now.length || reply.once_idle.length) page.says(`Reloading ${reply.now.length} now, ${reply.once_idle.length} once idle.`);
    else page.says("No running agents to reload.");
  };

  const reloadChanged = async (offer: HarnessOffer) => {
    const ended = await page.run("agent.reload", { which: { kind: "changed", harness: offer.harness, offer: offer.offer } });
    if (ended.end === "ok") reloadResult(ended.reply);
  };

  const reloadAll = async (harness: HarnessId) => {
    const ended = await page.run("agent.reload", { which: { kind: "all", harness } });
    if (ended.end === "ok") reloadResult(ended.reply);
  };

  const restartClaude = async () => {
    const ended = await page.run("agent.restart", { which: { kind: "all", harness: "claude" } });
    if (ended.end === "ok") reloadResult(ended.reply);
  };

  const rescanAccounts = async () => {
    const ended = await page.run("project.rescan", {});
    if (ended.end === "ok") page.says("Looked for accounts again.");
  };

  return (
    <>
      <Section title="Maintenance">
        {status?.shell_env_problem ? <p class="break-words px-3 text-sm text-warning">{status.shell_env_problem}</p> : null}
        <div class="flex flex-wrap gap-2 px-3 py-1">
          <Press
            command="project.rescan"
            does={async () => {
              const ended = await page.run("project.rescan", {});
              if (ended.end === "ok") page.says("Rescanned sessions and projects.");
            }}
          >
            Rescan sessions
          </Press>
          <Press
            command="setup.refresh_shell_env"
            does={async () => {
              const ended = await page.run("setup.refresh_shell_env", {});
              if (ended.end === "ok") page.says("Refreshed shell environment.");
            }}
          >
            Refresh shell environment
          </Press>
        </div>
        <p class="px-3 text-sm text-muted">Folder choosers and control tokens stay on {host}.</p>
      </Section>

      <Section title="Agent reloads">
        {(status?.offers ?? []).map((offer) => (
          <Card key={`${offer.harness}:${offer.offer}:${offer.later}`} class="mx-2">
            <div class="flex flex-wrap items-center gap-2">
              <div class="min-w-0 flex-1">
                <p class="truncate text-md font-semibold">{nameOf(offer.harness)}</p>
                <p class="break-words text-sm text-muted">{[OFFER_WORDS[offer.offer], offer.version].filter(Boolean).join(" · ")}</p>
              </div>
              {offer.later ? <Badge tone="plain">Deferred</Badge> : null}
            </div>
            <div class="flex flex-wrap gap-2">
              <Press key={`reload:${offer.harness}:${offer.offer}`} command="agent.reload" intent="primary" does={() => reloadChanged(offer)}>
                Reload now
              </Press>
              {!offer.later ? (
                <Press
                  key={`later:${offer.harness}:${offer.offer}`}
                  command="agent.reload_later"
                  does={() => page.run("agent.reload_later", { harness: offer.harness, offer: offer.offer })}
                >
                  Later
                </Press>
              ) : null}
            </div>
          </Card>
        ))}
        {activeHarnesses.length ? (
          <div class="flex flex-wrap gap-2 px-3 py-1">
            {activeHarnesses.map((harness) => (
              <Press key={`all:${harness}`} command="agent.reload" does={() => reloadAll(harness)}>
                Reload {nameOf(harness)} tabs
              </Press>
            ))}
            <Press key="restart:claude" command="agent.restart" does={restartClaude}>
              Restart Claude tabs
            </Press>
          </div>
        ) : (
          <Empty>No harnesses ready to reload.</Empty>
        )}
      </Section>

      <Section
        title="Accounts"
        end={
          <Press command="project.rescan" does={rescanAccounts}>
            Find accounts again
          </Press>
        }
      >
        <p class="px-3 text-sm text-muted">Adding accounts and setting defaults stay on {host}.</p>
        {!accounts ? (
          <Empty>The accounts aren't known yet.</Empty>
        ) : !accounts.length ? (
          <Empty>No accounts listed.</Empty>
        ) : (
          <div class="flex flex-col gap-2 px-2">
            {accounts.map((row) => <AccountCard key={`${row.harness}:${row.account}:${row.can_remove}`} row={row} />)}
          </div>
        )}
      </Section>

      {machines.length ? (
        <Section title="Fleet" count={machines.length}>
          <p class="px-3 text-sm text-muted">Renaming or removing machines stays on {host}.</p>
          {machines.map((machine) => (
            <FleetLine
              key={machine.machine}
              row={machine}
              session={openSessions.find((s) => machineIn(s.session) === machine.machine)}
              count={openSessions.filter((s) => machineIn(s.session) === machine.machine).length}
            />
          ))}
        </Section>
      ) : null}
    </>
  );
}

function AccountCard({ row }: { row: AccountRow }) {
  const page = usePage();
  const epoch = useShown((it) => it.welcome?.store_epoch);
  const linkNo = useShown((it) => it.link.no);
  const [renaming, setRenaming] = useState(false);
  const [label, setLabel] = useState(row.account);
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [busy, setBusy] = useState(false);

  const trimmed = label.trim();
  const isDirty = renaming && trimmed !== row.account;

  useEffect(() => {
    setConfirmRemove(false);
  }, [row.harness, row.account, epoch, linkNo]);

  useUnsent(page.core, isDirty, () => {
    setRenaming(false);
    setLabel(row.account);
  });

  const rename = async (event: Event) => {
    event.preventDefault();
    if (!trimmed || trimmed === row.account || busy) return;
    setBusy(true);
    try {
      const ended = await page.run("agent.account.rename", { harness: row.harness, account: row.account, label: trimmed });
      if (ended.end === "ok") {
        setRenaming(false);
        page.says(`Renamed account to ${trimmed}.`);
      }
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    const ended = await page.run("agent.account.remove", { harness: row.harness, account: row.account }, { link: linkNo });
    setConfirmRemove(false);
    if (ended.end === "ok") page.says(`Removed account ${row.account}.`);
  };

  // Never render `row.folder` (OnlyHere<HostPath>).
  const statusBits = [
    row.signed_in === true ? "Signed in" : row.signed_in === false ? "Signed out" : "",
    row.method,
    row.models !== undefined ? `${row.models} models` : "",
  ].filter(Boolean).join(" · ");

  return (
    <Card>
      <div class="flex flex-wrap items-center gap-2">
        <div class="min-w-0 flex-1">
          <p class="truncate text-md font-semibold">{[nameOf(row.harness), row.account].join(" · ")}</p>
          {statusBits ? <p class="break-words text-sm text-muted">{statusBits}</p> : null}
          {row.problem ? <p class="break-words text-sm text-danger">{row.problem}</p> : null}
        </div>
        {row.is_default ? <Badge tone="info">Default</Badge> : null}
      </div>
      <div class="flex flex-wrap gap-2">
        <May command="agent.account.rename">
          <Button label={`Rename ${row.harness} ${row.account}`} onClick={() => setRenaming((v) => !v)}>
            {renaming ? "Cancel rename" : "Rename"}
          </Button>
        </May>
        {row.can_remove ? (
          <May command="agent.account.remove">
            {confirmRemove ? (
              <>
                <Button onClick={() => setConfirmRemove(false)}>Keep account</Button>
                <Press key={`remove:${row.harness}:${row.account}`} command="agent.account.remove" intent="danger" does={remove}>
                  Confirm remove account
                </Press>
              </>
            ) : (
              <Button intent="danger" label={`Remove ${row.harness} ${row.account}`} onClick={() => setConfirmRemove(true)}>
                Remove…
              </Button>
            )}
          </May>
        ) : null}
      </div>
      {renaming ? (
        <May command="agent.account.rename">
          <form class="flex flex-wrap gap-2" onSubmit={(e) => void rename(e)}>
            <input
              class={FIELD}
              type="text"
              aria-label="Account name"
              placeholder="New account name"
              value={label}
              readOnly={busy}
              onInput={(e) => setLabel(e.currentTarget.value)}
            />
            <Button type="submit" intent="primary" isBusy={busy} disabled={!trimmed || trimmed === row.account}>
              Save account name
            </Button>
          </form>
        </May>
      ) : null}
    </Card>
  );
}

function FleetLine({ row, session, count }: { row: MachineRow; session?: { session: SessionId }; count: number }) {
  const page = usePage();
  const mayFocus = useMayEver(page.core, "session.focus");
  const statusText = [row.doing ?? row.problem ?? MACHINE_STATES[row.state], `${count} ${count === 1 ? "session" : "sessions"}`].filter(Boolean).join(" · ");
  return (
    <Line title={row.name} sub={statusText}>
      {RECONNECTS.includes(row.state) ? (
        <Press key={`connect:${row.machine}`} command="machine.connect" does={() => page.run("machine.connect", { machine: row.machine })}>
          Reconnect
        </Press>
      ) : null}
      {row.state === "online" && session && mayFocus ? (
        <Button onClick={() => page.toSession(session.session)}>Open</Button>
      ) : null}
    </Line>
  );
}

// ---- appearance & general

function Look() {
  const page = usePage(), settings = useViews((views) => views.settings?.settings);
  if (!settings) return <Empty>The settings aren't known yet.</Empty>;
  const set = byName(settings), sets = (setting: Setting) => void page.run("setting.set", { setting }), isStill = !!set.reduce_motion;
  return (
    <div class="flex flex-col gap-3">
      <Choice title="Theme" options={LOOKS} value={set.theme} picks={(value) => sets({ name: "theme", value })} />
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

function About() {
  const host = useHost(), status = useViews((views) => views.status), policy = useViews((views) => views.settings?.policy), next = status?.update.version;
  const may = policy && `Overall level of what agents may do: ${named(policy.level)}, set on ${host} only`;
  return <Line title={host} sub={[status && `Deckhand ${status.version}`, may].filter(Boolean).join(" · ")}>{next && next !== status.version ? <Badge tone="info">{next} is out</Badge> : null}</Line>;
}
